//! HTTP client for the Netpulse backend used by the Fitness First app.
//!
//! Endpoints were reverse-engineered from the Fitness First Android app (Netpulse platform).

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{
    Method, StatusCode,
    blocking::{Client as Http, RequestBuilder, Response},
    header::{ACCEPT, COOKIE, SET_COOKIE},
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    models::{CheckIn, CheckInHistory, Club, GroupXClass, NewsItem, Workout, WorkoutList},
    session::{Credentials, ENV_BASE_URL, ENV_CLUB, Session},
};

/// Default backend of the Fitness First Germany app; override with `$FITNESSFIRST_BASE_URL`.
pub const DEFAULT_BASE_URL: &str = "https://fitnessfirst.netpulse.com";
const APP_VERSION: &str = "3.1";
const APP_VERSION_CODE: &str = "328";
/// The app fetches schedules in chunks of at most 28 days.
const MAX_RANGE_MS: i64 = 28 * 24 * 60 * 60 * 1000;

pub struct Client {
    http: Http,
    base_url: String,
    pub session: Session,
}

impl Client {
    pub fn new(mut session: Session) -> Result<Self> {
        let base_url = base_url()?;
        // A session (cookie, user and chain ids) is only valid for the backend it came from.
        // Sessions saved before the base URL was configurable belong to the default backend.
        if session.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL) != base_url {
            session = Session {
                device_uid: session.device_uid,
                ..Session::default()
            };
        }
        let http = Http::builder()
            .user_agent(format!("fitnessfirst-cli/{}", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base_url,
            session,
        })
    }

    fn user_agent_header(&mut self) -> String {
        format!(
            "clientType=MOBILE_DEVICE; devicePlatform=ANDROID; deviceUid={}; \
             applicationName=Fitness First; applicationVersion={APP_VERSION}; \
             applicationVersionCode={APP_VERSION_CODE}",
            self.session.device_uid()
        )
    }

    /// Base request with the headers the app sends. Booking endpoints return 403 without them.
    fn request(&mut self, method: Method, path: &str) -> RequestBuilder {
        let ua = self.user_agent_header();
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .header(ACCEPT, "application/json")
            .header("X-NP-API-Version", "1.5")
            .header("X-NP-APP-Version", APP_VERSION)
            .header("X-NP-User-Agent", ua);
        if let Some(cookie) = &self.session.cookie {
            req = req.header(COOKIE, cookie.as_str());
        }
        req
    }

    // ---------------------------------------------------------------- auth

    /// Logs in and stores the session. Returns the home club name from the login response.
    pub fn login(&mut self, creds: &Credentials) -> Result<Option<String>> {
        self.session.cookie = None;
        let resp = self
            .request(Method::POST, "/np/exerciser/login")
            .form(&[
                ("username", creds.username.as_str()),
                ("password", creds.password.as_str()),
            ])
            .send()
            .context("login request failed")?;

        let status = resp.status();
        let cookie = resp
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("JSESSIONID="))
            .and_then(|v| v.split(';').next())
            .map(str::to_owned);
        let body: Value = resp.json().unwrap_or(Value::Null);

        if !status.is_success() {
            let cause = body["cause"].as_str().unwrap_or_default();
            let message = body["message"].as_str().unwrap_or_default();
            bail!(match (status.as_u16(), cause) {
                (401, "userAccountTemporarilyLocked") => format!(
                    "Account temporarily locked ({} min)",
                    body["data"]["lockoutDurationMinutes"].as_i64().unwrap_or(5)
                ),
                (401, "loginFailureAttemptsExceeded") =>
                    "Too many failed login attempts".to_owned(),
                (401, _) => "Wrong e-mail or password".to_owned(),
                _ => format!("Login failed ({status}): {cause} {message}"),
            });
        }

        let s = &mut self.session;
        s.cookie =
            Some(cookie.ok_or_else(|| anyhow!("login response contained no session cookie"))?);
        s.username = Some(creds.username.clone());
        s.uuid = body["uuid"].as_str().map(str::to_owned);
        s.first_name = body["firstName"].as_str().map(str::to_owned);
        s.last_name = body["lastName"].as_str().map(str::to_owned);
        s.chain_uuid = body["chainUuid"].as_str().map(str::to_owned);
        s.base_url = Some(self.base_url.clone());
        s.save()?;
        Ok(body["homeClubName"].as_str().map(str::to_owned))
    }

    pub fn logout(&mut self) -> Result<()> {
        if self.session.cookie.is_some() {
            // Best effort; the session is dropped locally either way.
            let _ = self.request(Method::POST, "/np/logout").send();
        }
        self.session.cookie = None;
        self.session.save()
    }

    /// Sends a request; on 401/403 logs in again (if credentials are available) and retries
    /// once. Some endpoints (e.g. club news) answer an expired session with 403 instead of 401.
    fn send(&mut self, build: impl Fn(&mut Self) -> RequestBuilder) -> Result<Response> {
        if self.session.cookie.is_none() {
            self.relogin()?;
        }
        let resp = build(self).send()?;
        if !matches!(
            resp.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Ok(resp);
        }
        self.relogin()?;
        Ok(build(self).send()?)
    }

    fn relogin(&mut self) -> Result<()> {
        let creds = Credentials::resolve(&self.session).ok_or_else(|| {
            anyhow!("session expired and no credentials found – run `fitnessfirst login`")
        })?;
        self.login(&creds).map(|_| ())
    }

    fn json<T: DeserializeOwned>(resp: Response) -> Result<T> {
        let status = resp.status();
        let text = resp.text()?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_owned))
                .unwrap_or(text);
            bail!("HTTP {status}: {msg}");
        }
        serde_json::from_str(&text).with_context(|| "unexpected response format")
    }

    fn get<T: DeserializeOwned>(&mut self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let resp = self.send(|c| c.request(Method::GET, path).query(query))?;
        Self::json(resp)
    }

    fn post<T: DeserializeOwned>(&mut self, path: &str, form: &[(&str, String)]) -> Result<T> {
        let resp = self.send(|c| c.request(Method::POST, path).form(form))?;
        Self::json(resp)
    }

    // ---------------------------------------------------------------- clubs

    pub fn clubs(&mut self) -> Result<Vec<Club>> {
        if self.session.chain_uuid.is_none() {
            self.relogin()?;
        }
        let chain = self.session.chain_uuid.clone().unwrap_or_default();
        let mut clubs: Vec<Club> = self.get(
            &format!("/np/locations/v1.0/gym-chains/{chain}/location-details"),
            &[],
        )?;
        clubs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(clubs)
    }

    /// Looks up a club by uuid in the chain's club list.
    pub fn club(&mut self, club_uuid: &str) -> Result<Club> {
        let club_uuid = validate_club_uuid(club_uuid)?;
        self.clubs()?
            .into_iter()
            .find(|c| c.uuid == club_uuid)
            .ok_or_else(|| anyhow!("unknown club {club_uuid} – see `fitnessfirst clubs list`"))
    }

    /// The user's current home club, read from the profile (always up to date, unlike the
    /// login response). Only `homeClubUuid` is taken; the profile also holds sensitive fields.
    pub fn home_club_uuid(&mut self) -> Result<String> {
        let uuid = self.require_uuid()?;
        let profile: Value = self.get(&format!("/np/exerciser/{uuid}/profile"), &[])?;
        profile["homeClubUuid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("profile contains no home club"))
    }

    /// Club to operate on: explicit `--club` uuid, else `$FITNESSFIRST_CLUB`, else the home club.
    pub fn club_uuid(&mut self, explicit: Option<&str>) -> Result<String> {
        if let Some(c) = explicit {
            return validate_club_uuid(c);
        }
        if let Some(c) = std::env::var(ENV_CLUB)
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            return validate_club_uuid(&c).map_err(|e| anyhow!("{ENV_CLUB}: {e}"));
        }
        self.home_club_uuid()
    }

    // ---------------------------------------------------------------- classes

    pub fn classes(
        &mut self,
        club_uuid: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<GroupXClass>> {
        let uuid = self.require_uuid()?;
        let path = format!("/np/company/{club_uuid}/classes");
        let mut out = Vec::new();
        let mut from = start_ms;
        while from < end_ms {
            let to = (from + MAX_RANGE_MS).min(end_ms);
            let chunk: Vec<GroupXClass> = self.get(
                &path,
                &[
                    ("startDateTime", from.to_string()),
                    ("endDateTime", to.to_string()),
                    ("exerciserUuid", uuid.clone()),
                ],
            )?;
            out.extend(chunk);
            from = to;
        }
        out.sort_by_key(|c| c.brief.start_date_time);
        out.dedup_by(|a, b| a.brief.id == b.brief.id);
        Ok(out)
    }

    pub fn class(&mut self, club_uuid: &str, class_id: &str) -> Result<GroupXClass> {
        // Class ids look like `123:456`; the colon must stay unencoded.
        self.get(&format!("/np/company/{club_uuid}/class/{class_id}"), &[])
    }

    pub fn bookings(&mut self, club_uuid: &str) -> Result<Vec<GroupXClass>> {
        let uuid = self.require_uuid()?;
        let mut list: Vec<GroupXClass> = self.get(
            &format!("/np/exerciser/{uuid}/schedule"),
            &[("clubUuid", club_uuid.to_owned())],
        )?;
        list.sort_by_key(|c| c.brief.start_date_time);
        Ok(list)
    }

    pub fn book(
        &mut self,
        club_uuid: &str,
        class_id: &str,
        spot: Option<&str>,
    ) -> Result<GroupXClass> {
        let mut form = vec![("exerciserUuid", self.require_uuid()?)];
        if let Some(spot) = spot {
            form.push(("spot", spot.to_owned()));
        }
        self.post(
            &format!("/np/company/{club_uuid}/class/{class_id}/addExerciser"),
            &form,
        )
    }

    pub fn cancel(&mut self, club_uuid: &str, class_id: &str) -> Result<GroupXClass> {
        let form = [("exerciserUuid", self.require_uuid()?)];
        self.post(
            &format!("/np/company/{club_uuid}/class/{class_id}/removeExerciser"),
            &form,
        )
    }

    pub fn join_waitlist(&mut self, club_uuid: &str, class_id: &str) -> Result<GroupXClass> {
        let form = [("exerciserUuid", self.require_uuid()?)];
        self.post(
            &format!("/np/company/{club_uuid}/class/{class_id}/waitlist/addExerciser"),
            &form,
        )
    }

    pub fn leave_waitlist(&mut self, club_uuid: &str, class_id: &str) -> Result<GroupXClass> {
        let form = [("exerciserUuid", self.require_uuid()?)];
        self.post(
            &format!("/np/company/{club_uuid}/class/{class_id}/waitlist/removeExerciser"),
            &form,
        )
    }

    // ---------------------------------------------------------------- activity

    /// Check-ins between two local times (`YYYY-MM-DDTHH:MM:SS`, in the club's time zone).
    /// The API returns them unsorted; the result is newest first.
    pub fn checkins(&mut self, start: &str, end: &str) -> Result<Vec<CheckIn>> {
        let uuid = self.require_uuid()?;
        let resp: CheckInHistory = self.get(
            &format!("/np/exercisers/{uuid}/check-ins/history"),
            &[("startDate", start.to_owned()), ("endDate", end.to_owned())],
        )?;
        let mut list = resp.check_ins;
        list.sort_by(|a, b| b.check_in_date.cmp(&a.check_in_date));
        Ok(list)
    }

    /// News posted by the user's clubs.
    pub fn club_news(&mut self) -> Result<Vec<NewsItem>> {
        let mut list: Vec<NewsItem> = self.get("/np/exerciser/club-news", &[])?;
        list.sort_by_key(|n| std::cmp::Reverse(n.start()));
        Ok(list)
    }

    /// Workouts completed in `[after, before)` (UTC, RFC 3339 with `Z`), newest first.
    /// Includes workouts synced from connected apps (e.g. Apple Health).
    pub fn workouts(&mut self, after: &str, before: &str) -> Result<Vec<Workout>> {
        let uuid = self.require_uuid()?;
        let resp: WorkoutList = self.get(
            &format!("/workouts/api/workouts/v2.3/exercisers/{uuid}/workouts"),
            &[
                ("completedAfter", after.to_owned()),
                ("completedBefore", before.to_owned()),
                ("languageCode", "en".to_owned()),
            ],
        )?;
        let mut list = resp.workouts;
        list.sort_by_key(|w| std::cmp::Reverse(w.sort_key()));
        Ok(list)
    }

    fn require_uuid(&mut self) -> Result<String> {
        if self.session.uuid.is_none() {
            self.relogin()?;
        }
        Ok(self.session.require_uuid()?.to_owned())
    }
}

/// Club arguments must be uuids (see `fitnessfirst clubs list`).
fn validate_club_uuid(value: &str) -> Result<String> {
    let v = value.trim();
    uuid::Uuid::parse_str(v)
        .map(|_| v.to_lowercase())
        .map_err(|_| anyhow!("invalid club uuid \"{v}\" – see `fitnessfirst clubs list`"))
}

/// Base URL from `$FITNESSFIRST_BASE_URL` (without trailing slash), else the Fitness First default.
fn base_url() -> Result<String> {
    let Some(raw) = std::env::var(ENV_BASE_URL)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
    else {
        return Ok(DEFAULT_BASE_URL.to_owned());
    };
    let url = reqwest::Url::parse(&raw)
        .map_err(|e| anyhow!("{ENV_BASE_URL}: invalid URL \"{raw}\" ({e})"))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        bail!("{ENV_BASE_URL}: expected an http(s) URL, got \"{raw}\"");
    }
    Ok(raw)
}
