//! Response types of the Netpulse API (only the fields we use; unknown fields are ignored).

use std::collections::BTreeMap;

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};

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
