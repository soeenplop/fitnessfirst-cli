//! Higher-level operations shared by the CLI and the MCP server.

use anyhow::{Result, anyhow, bail};
use chrono::{Duration, Local, NaiveDate, TimeZone};

use crate::{
    api::Client,
    models::{GroupXClass, WorkoutExercise},
};

#[derive(Debug, Default, Clone)]
pub struct ClassQuery {
    pub club: Option<String>,
    /// `YYYY-MM-DD`, `today` or `tomorrow`; default: now.
    pub from: Option<String>,
    pub days: Option<i64>,
    /// Case-insensitive substring of class name, instructor or activity.
    pub search: Option<String>,
    /// Only classes that can still be booked directly.
    pub available: bool,
    /// Only classes the user is booked or waitlisted for.
    pub booked: bool,
}

pub fn parse_from(from: Option<&str>) -> Result<i64> {
    let today = Local::now().date_naive();
    let date = match from.map(|s| s.trim().to_lowercase()) {
        None => return Ok(Local::now().timestamp_millis()),
        Some(s) if s == "today" => return Ok(Local::now().timestamp_millis()),
        Some(s) if s == "tomorrow" => today + Duration::days(1),
        Some(s) => NaiveDate::parse_from_str(&s, "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(&s, "%d.%m.%Y"))
            .map_err(|_| anyhow!("invalid date \"{s}\" (expected YYYY-MM-DD)"))?,
    };
    let start = Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).expect("midnight"))
        .earliest()
        .ok_or_else(|| anyhow!("invalid local time"))?;
    Ok(start.timestamp_millis())
}

pub fn list_classes(client: &mut Client, q: &ClassQuery) -> Result<(String, Vec<GroupXClass>)> {
    let club = client.club_uuid(q.club.as_deref())?;
    let start = parse_from(q.from.as_deref())?;
    let days = q.days.unwrap_or(7).clamp(1, 60);
    let end = start + days * 24 * 60 * 60 * 1000;
    let needle = q.search.as_ref().map(|s| s.to_lowercase());

    let classes = client
        .classes(&club, start, end)?
        .into_iter()
        .filter(|c| c.brief.end_date_time > Local::now().timestamp_millis())
        .filter(|c| {
            let Some(n) = &needle else { return true };
            let hay = format!(
                "{} {} {}",
                c.brief.name,
                c.brief
                    .instructor
                    .as_ref()
                    .and_then(|i| i.full_name.as_deref())
                    .unwrap_or(""),
                c.brief
                    .activity
                    .as_ref()
                    .and_then(|a| a.description.as_deref())
                    .unwrap_or("")
            )
            .to_lowercase();
            hay.contains(n)
        })
        .filter(|c| !q.available || (c.can("ADD_TO_CLASS") && !c.is_full() && !c.is_booked()))
        .filter(|c| !q.booked || c.is_booked() || c.is_waitlisted())
        .collect();
    Ok((club, classes))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookOutcome {
    Booked,
    Waitlisted,
}

pub fn book(
    client: &mut Client,
    club: Option<&str>,
    class_id: &str,
    spot: Option<&str>,
    waitlist_if_full: bool,
) -> Result<(BookOutcome, GroupXClass)> {
    let club = client.club_uuid(club)?;
    let current = client.class(&club, class_id)?;
    if current.is_booked() {
        bail!("already booked for \"{}\"", current.brief.name);
    }
    if current.is_waitlisted() {
        bail!("already on the waitlist for \"{}\"", current.brief.name);
    }
    let bookable = current.can("ADD_TO_CLASS") && !current.is_full();
    if !bookable {
        if waitlist_if_full && current.can("ADD_TO_WAITLIST") {
            let c = client.join_waitlist(&club, class_id)?;
            return Ok((BookOutcome::Waitlisted, c));
        }
        bail!(
            "\"{}\" cannot be booked (booked {}, available actions: {})",
            current.brief.name,
            current.capacity_line(),
            current
                .attendee_details
                .as_ref()
                .map(|a| a.available_actions.join(", "))
                .unwrap_or_default()
        );
    }
    let c = client.book(&club, class_id, spot)?;
    if !c.is_booked() {
        bail!("server did not confirm the booking");
    }
    Ok((BookOutcome::Booked, c))
}

/// Cancels a booking or leaves the waitlist, whichever applies.
pub fn cancel(client: &mut Client, club: Option<&str>, class_id: &str) -> Result<GroupXClass> {
    let club = client.club_uuid(club)?;
    let current = client.class(&club, class_id)?;
    if current.is_booked() {
        client.cancel(&club, class_id)
    } else if current.is_waitlisted() {
        client.leave_waitlist(&club, class_id)
    } else {
        bail!(
            "neither booked nor waitlisted for \"{}\"",
            current.brief.name
        )
    }
}

/// Date window for history queries: from `since` (or `days` back from today) up to now.
#[derive(Debug, Clone, Copy)]
pub struct History {
    pub start: chrono::DateTime<Local>,
    pub end: chrono::DateTime<Local>,
}

impl History {
    pub fn new(since: Option<&str>, days: Option<i64>) -> Result<Self> {
        let end = Local::now();
        let start = match since {
            Some(s) => parse_from(Some(s))?,
            None => {
                let days = days.unwrap_or(30).max(1);
                parse_from(Some(
                    &(end.date_naive() - Duration::days(days - 1)).to_string(),
                ))?
            }
        };
        let start = Local
            .timestamp_millis_opt(start)
            .single()
            .ok_or_else(|| anyhow!("invalid start date"))?;
        if start > end {
            bail!("start date lies in the future");
        }
        Ok(Self { start, end })
    }

    /// Club-local timestamps as the check-in endpoint expects them.
    pub fn local_bounds(&self) -> (String, String) {
        let f = "%Y-%m-%dT%H:%M:%S";
        (
            self.start.format(f).to_string(),
            self.end
                .date_naive()
                .and_hms_opt(23, 59, 59)
                .expect("valid")
                .format(f)
                .to_string(),
        )
    }

    /// UTC timestamps as the workout endpoint expects them.
    pub fn utc_bounds(&self) -> (String, String) {
        let f = "%Y-%m-%dT%H:%M:%SZ";
        let end = self.end + Duration::minutes(1);
        (
            self.start.with_timezone(&chrono::Utc).format(f).to_string(),
            end.with_timezone(&chrono::Utc).format(f).to_string(),
        )
    }
}

/// Exercises of all workouts in the window, newest first; daily summaries only if asked.
pub fn workouts(client: &mut Client, range: &History, daily: bool) -> Result<Vec<WorkoutExercise>> {
    let (after, before) = range.utc_bounds();
    Ok(client
        .workouts(&after, &before)?
        .into_iter()
        .flat_map(|w| w.exercises)
        .filter(|e| daily || !e.is_daily_routine())
        .collect())
}
