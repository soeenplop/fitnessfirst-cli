//! Response types of the Netpulse API (only the fields we use; unknown fields are ignored).

use std::collections::BTreeMap;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Club {
    pub uuid: String,
    pub name: String,
    pub timezone: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub url: Option<String>,
    pub address: Option<Address>,
    pub working_hours: Option<BTreeMap<String, String>>,
    pub utilization: Option<Utilization>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Address {
    pub address_line1: Option<String>,
    pub city: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Utilization {
    pub total_capacity: Option<u32>,
    pub used_capacity: Option<u32>,
}

impl Club {
    pub fn address_line(&self) -> String {
        self.address
            .as_ref()
            .map(|a| {
                format!(
                    "{}, {} {}",
                    a.address_line1.as_deref().unwrap_or(""),
                    a.postal_code.as_deref().unwrap_or(""),
                    a.city.as_deref().unwrap_or("")
                )
            })
            .unwrap_or_default()
    }

    pub fn utilization_line(&self) -> Option<String> {
        let u = self.utilization.as_ref()?;
        let (used, total) = (u.used_capacity?, u.total_capacity?);
        Some(format!("{used}/{total}"))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupXClass {
    pub brief: Brief,
    pub details: Option<Details>,
    pub attendee_details: Option<AttendeeDetails>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Brief {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub class_type: Option<String>,
    /// Epoch milliseconds.
    pub start_date_time: i64,
    pub end_date_time: i64,
    pub max_capacity: Option<i64>,
    pub total_booked: Option<i64>,
    pub waitlist_capacity: Option<i64>,
    pub waitlist_booked: Option<i64>,
    pub available_spots: Option<Vec<String>>,
    pub instructor: Option<Instructor>,
    pub activity: Option<Activity>,
    pub booked: Option<bool>,
    pub waitlisted: Option<bool>,
    pub cancelled: Option<bool>,
    pub club_uuid: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Instructor {
    pub full_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Activity {
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Details {
    pub description: Option<String>,
    pub room: Option<Room>,
    /// Shape varies between clubs, kept raw.
    pub level: Option<serde_json::Value>,
    pub booking_window_start: Option<i64>,
    pub booking_window_end: Option<i64>,
    pub cancellation_window_end: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Room {
    pub id: Option<String>,
    pub description: Option<String>,
}

impl Room {
    pub fn label(&self) -> Option<String> {
        self.description.clone().or_else(|| self.id.clone())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AttendeeDetails {
    pub booked: Option<bool>,
    pub spot_booked: Option<serde_json::Value>,
    pub waitlist_booked: Option<bool>,
    pub waitlist_position: Option<i64>,
    pub available_actions: Vec<String>,
}

impl GroupXClass {
    pub fn start(&self) -> DateTime<Local> {
        millis_to_local(self.brief.start_date_time)
    }

    pub fn end(&self) -> DateTime<Local> {
        millis_to_local(self.brief.end_date_time)
    }

    pub fn is_booked(&self) -> bool {
        self.attendee_details
            .as_ref()
            .and_then(|a| a.booked)
            .unwrap_or(false)
            || self.brief.booked.unwrap_or(false)
    }

    pub fn is_waitlisted(&self) -> bool {
        self.attendee_details
            .as_ref()
            .and_then(|a| a.waitlist_booked)
            .unwrap_or(false)
            || self.brief.waitlisted.unwrap_or(false)
    }

    pub fn is_full(&self) -> bool {
        matches!(
            (self.brief.total_booked, self.brief.max_capacity),
            (Some(b), Some(m)) if m > 0 && b >= m
        )
    }

    pub fn can(&self, action: &str) -> bool {
        self.attendee_details
            .as_ref()
            .is_some_and(|a| a.available_actions.iter().any(|x| x == action))
    }

    pub fn capacity_line(&self) -> String {
        match (self.brief.total_booked, self.brief.max_capacity) {
            (Some(b), Some(m)) => format!("{b}/{m}"),
            _ => "-".into(),
        }
    }

    /// Compact, human-friendly JSON used by `--format json` and the MCP server.
    pub fn summary(&self, with_details: bool) -> serde_json::Value {
        let mut v = serde_json::json!({
            "id": self.brief.id,
            "name": self.brief.name.trim(),
            "start": self.start().to_rfc3339(),
            "end": self.end().to_rfc3339(),
            "instructor": self.brief.instructor.as_ref().and_then(|i| i.full_name.clone()),
            "activity": self.brief.activity.as_ref().and_then(|a| a.description.clone()),
            "room": self.details.as_ref().and_then(|d| d.room.as_ref()).and_then(Room::label),
            "bookedCount": self.brief.total_booked,
            "capacity": self.brief.max_capacity,
            "waitlistCount": self.brief.waitlist_booked,
            "waitlistCapacity": self.brief.waitlist_capacity,
            "status": self.status(),
            "isBooked": self.is_booked(),
            "isWaitlisted": self.is_waitlisted(),
            "availableActions": self.attendee_details.as_ref().map(|a| a.available_actions.clone()).unwrap_or_default(),
            "clubUuid": self.brief.club_uuid,
        });
        if with_details && let Some(d) = &self.details {
            v["description"] = d.description.as_deref().map(str::trim).into();
            v["level"] = d.level.clone().into();
            v["bookingWindowStart"] = d
                .booking_window_start
                .map(|t| millis_to_local(t).to_rfc3339())
                .into();
            v["bookingWindowEnd"] = d
                .booking_window_end
                .map(|t| millis_to_local(t).to_rfc3339())
                .into();
            v["cancellationWindowEnd"] = d
                .cancellation_window_end
                .map(|t| millis_to_local(t).to_rfc3339())
                .into();
            v["availableSpots"] = self.brief.available_spots.clone().into();
        }
        v
    }

    pub fn status(&self) -> &'static str {
        if self.brief.cancelled.unwrap_or(false) {
            "cancelled"
        } else if self.is_booked() {
            "booked"
        } else if self.is_waitlisted() {
            "waitlisted"
        } else if self.is_full() {
            "full"
        } else {
            ""
        }
    }
}

pub fn millis_to_local(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

// ---------------------------------------------------------------- activity

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CheckInHistory {
    pub check_ins: Vec<CheckIn>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CheckIn {
    #[serde(rename(deserialize = "gymLocationName", serialize = "club"))]
    pub club: String,
    #[serde(rename(deserialize = "gymLocationAddress", serialize = "address"))]
    pub address: Option<String>,
    /// Local time in the club's time zone, `YYYY-MM-DDTHH:MM:SS`.
    #[serde(rename(deserialize = "checkInDate", serialize = "date"))]
    pub check_in_date: String,
    pub timezone: Option<String>,
}

impl CheckIn {
    pub fn local(&self) -> Option<NaiveDateTime> {
        NaiveDateTime::parse_from_str(&self.check_in_date, "%Y-%m-%dT%H:%M:%S").ok()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewsItem {
    pub id: Value,
    pub title: String,
    pub description: Option<String>,
    #[serde(skip_serializing)]
    pub description_html: Option<String>,
    pub custom_url: Option<String>,
    #[serde(deserialize_with = "lenient_millis")]
    pub start_date: Option<i64>,
    #[serde(deserialize_with = "lenient_millis")]
    pub end_date: Option<i64>,
}

impl NewsItem {
    pub fn start(&self) -> Option<DateTime<Local>> {
        self.start_date.map(millis_to_local)
    }

    pub fn end(&self) -> Option<DateTime<Local>> {
        self.end_date.map(millis_to_local)
    }

    pub fn url(&self) -> Option<&str> {
        self.custom_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
    }

    /// Plain-text body. Derived from the HTML version when present, because the plain
    /// `description` has its line breaks flattened.
    pub fn text(&self) -> String {
        let from_html = strip_html(self.description_html.as_deref().unwrap_or(""));
        if !from_html.is_empty() {
            return from_html;
        }
        self.description.as_deref().unwrap_or("").trim().to_owned()
    }

    pub fn summary(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title.trim(),
            "text": self.text(),
            "url": self.url(),
            "start": self.start().map(|d| d.to_rfc3339()),
            "end": self.end().map(|d| d.to_rfc3339()),
        })
    }
}

/// Timestamps come as numbers or numeric strings depending on the endpoint version.
fn lenient_millis<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

fn strip_html(html: &str) -> String {
    let html = html
        .replace("</div><div>", "</div>\n<div>")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("</div>", "\n")
        .replace("</p>", "\n");
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        // Lines trimmed, at most one blank line between paragraphs.
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkoutList {
    pub workouts: Vec<Workout>,
}

/// A logged workout. The API groups exercises into workouts; in practice each workout has one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Workout {
    pub code: String,
    pub completed_at: Option<DateTime<chrono::Utc>>,
    pub workout_plan_label: Option<String>,
    pub exercises: Vec<WorkoutExercise>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkoutExercise {
    pub code: String,
    pub name: Option<String>,
    pub completed_at: Option<DateTime<chrono::Utc>>,
    pub source: Option<Label>,
    pub exercise: Option<ExerciseInfo>,
    /// Measurements such as `duration` (sec), `distance` (km), `calories` (kcal).
    pub attributes: BTreeMap<String, Measurement>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Label {
    pub code: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ExerciseInfo {
    pub label: Option<String>,
    pub category: Option<Label>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Measurement {
    pub unit: Option<String>,
    /// Number or numeric string, depending on the source.
    pub value: Value,
}

/// Name of the daily activity summary synced from health apps (not a real workout).
pub const DAILY_ROUTINE: &str = "Daily routine";

impl Workout {
    pub fn sort_key(&self) -> Option<DateTime<chrono::Utc>> {
        self.completed_at
    }
}

impl WorkoutExercise {
    pub fn name(&self) -> &str {
        self.name
            .as_deref()
            .or_else(|| self.exercise.as_ref().and_then(|e| e.label.as_deref()))
            .unwrap_or("Workout")
            .trim()
    }

    pub fn is_daily_routine(&self) -> bool {
        self.name() == DAILY_ROUTINE
    }

    pub fn completed(&self) -> Option<DateTime<Local>> {
        self.completed_at.map(|d| d.with_timezone(&Local))
    }

    pub fn category(&self) -> Option<&str> {
        self.exercise.as_ref()?.category.as_ref()?.label.as_deref()
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_ref()?.label.as_deref()
    }

    pub fn metric(&self, key: &str) -> Option<f64> {
        let v = &self.attributes.get(key)?.value;
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            .filter(|n| n.is_finite())
    }

    /// Duration in seconds (0 means unknown, e.g. for daily summaries).
    pub fn duration_secs(&self) -> Option<i64> {
        self.metric("duration").map(|d| d as i64).filter(|d| *d > 0)
    }

    pub fn distance_km(&self) -> Option<f64> {
        self.metric("distance").filter(|d| *d > 0.0)
    }

    pub fn calories(&self) -> Option<i64> {
        self.metric("calories").map(|c| c as i64)
    }

    pub fn summary(&self) -> Value {
        json!({
            "code": self.code,
            "completedAt": self.completed().map(|d| d.to_rfc3339()),
            "name": self.name(),
            "category": self.category(),
            "source": self.source(),
            "durationSec": self.duration_secs(),
            "distanceKm": self.distance_km().map(|d| (d * 100.0).round() / 100.0),
            "calories": self.calories(),
            "activityPoints": self.metric("activity_points").map(|p| p as i64),
        })
    }
}
