//! Minimal MCP server (JSON-RPC 2.0 over stdio, newline-delimited).
//!
//! stdout carries protocol messages only; diagnostics go to stderr.

use std::io::{self, BufRead, Write};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

use crate::{
    api::Client,
    ops::{self, BookOutcome, ClassQuery, History},
};

const PROTOCOL_VERSION: &str = "2025-06-18";

pub fn serve(mut client: Client) -> Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_msg(
                    &mut stdout,
                    &error(Value::Null, -32700, &format!("parse error: {e}")),
                )?;
                continue;
            }
        };
        // Batches are not used by current clients; handle single messages only.
        let Some(id) = msg.get("id").cloned() else {
            continue; // notification (e.g. notifications/initialized)
        };
        let method = msg["method"].as_str().unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let response = match method {
            "initialize" => {
                let version = params["protocolVersion"]
                    .as_str()
                    .unwrap_or(PROTOCOL_VERSION);
                result(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "fitnessfirst", "version": env!("CARGO_PKG_VERSION") },
                        "instructions": "Fitness First (Germany): look up clubs and classes, book and cancel classes. \
                            Without `club`, $FITNESSFIRST_CLUB or else the user's home club is used; club ids come from list_clubs. \
                            Before book_class/cancel_class, find the class id via list_classes and let the user confirm."
                    }),
                )
            }
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({ "tools": tools() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let outcome = call_tool(&mut client, name, &args);
                let _ = client.session.save();
                match outcome {
                    Ok(v) => result(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v)? }],
                            "structuredContent": wrap_structured(v),
                            "isError": false
                        }),
                    ),
                    Err(e) => result(
                        id,
                        json!({ "content": [{ "type": "text", "text": format!("Error: {e:#}") }], "isError": true }),
                    ),
                }
            }
            other => error(id, -32601, &format!("method not found: {other}")),
        };
        write_msg(&mut stdout, &response)?;
    }
    Ok(())
}

fn write_msg(out: &mut impl Write, msg: &Value) -> Result<()> {
    writeln!(out, "{}", serde_json::to_string(msg)?)?;
    out.flush()?;
    Ok(())
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// structuredContent must be an object.
fn wrap_structured(v: Value) -> Value {
    if v.is_object() {
        v
    } else {
        json!({ "result": v })
    }
}

fn tools() -> Value {
    let club = json!({ "type": "string", "description": "Club uuid as returned by list_clubs. Defaults to $FITNESSFIRST_CLUB, then the user's home club." });
    let since = json!({ "type": "string", "description": "Start date YYYY-MM-DD; overrides days" });
    let days = json!({ "type": "integer", "minimum": 1, "description": "Number of days back from today (default 30)" });
    let class_id = json!({ "type": "string", "description": "Class id from list_classes, e.g. \"1247597710:3393817565\"" });
    json!([
        {
            "name": "whoami",
            "title": "Current user",
            "description": "Shows the logged-in user, the home club and the club used when `club` is omitted (activeClub).",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "list_clubs",
            "title": "List clubs",
            "description": "Lists all Fitness First clubs in Germany with address, opening hours and current utilization.",
            "inputSchema": {
                "type": "object",
                "properties": { "search": { "type": "string", "description": "Filter by name or city" } }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "list_classes",
            "title": "Class schedule",
            "description": "Class schedule of a club with capacity and booking status.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "club": club,
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD, \"today\" or \"tomorrow\". Default: now." },
                    "days": { "type": "integer", "minimum": 1, "maximum": 60, "description": "Number of days (default 7)" },
                    "search": { "type": "string", "description": "Filter by class name, instructor or category" },
                    "available_only": { "type": "boolean", "description": "Only directly bookable classes with free spots" },
                    "booked_only": { "type": "boolean", "description": "Only booked or waitlisted classes" }
                }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "get_class",
            "title": "Class details",
            "description": "Class details including description, room, booking and cancellation windows.",
            "inputSchema": {
                "type": "object",
                "properties": { "class_id": class_id, "club": club },
                "required": ["class_id"]
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "my_bookings",
            "title": "My bookings",
            "description": "The user's upcoming class bookings at a club.",
            "inputSchema": { "type": "object", "properties": { "club": club } },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "book_class",
            "title": "Book class",
            "description": "Books the user into a class. Optionally joins the waitlist if the class is full.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "class_id": class_id,
                    "club": club,
                    "spot": { "type": "string", "description": "Spot number, only for classes with spot selection" },
                    "waitlist_if_full": { "type": "boolean", "description": "Join the waitlist if the class is full" }
                },
                "required": ["class_id"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true }
        },
        {
            "name": "cancel_class",
            "title": "Cancel class",
            "description": "Cancels a class booking or removes the user from the waitlist.",
            "inputSchema": {
                "type": "object",
                "properties": { "class_id": class_id, "club": club },
                "required": ["class_id"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true }
        },
        {
            "name": "list_checkins",
            "title": "Check-ins",
            "description": "The user's gym check-ins (club visits), newest first.",
            "inputSchema": { "type": "object", "properties": { "since": since, "days": days } },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "club_news",
            "title": "Club news",
            "description": "News posted by the user's clubs (opening hours, closures, events).",
            "inputSchema": {
                "type": "object",
                "properties": { "include_expired": { "type": "boolean", "description": "Also return expired news" } }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "list_workouts",
            "title": "Workouts",
            "description": "The user's logged workouts (synced from connected apps like Apple Health, EGYM machine circuits, manually logged strength training), newest first. Duration in seconds, distance in km. Use get_workout for exercises and sets.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since": since,
                    "days": days,
                    "include_daily": { "type": "boolean", "description": "Include the daily activity summaries (\"Daily routine\") synced from health apps" }
                }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "get_workout",
            "title": "Workout details",
            "description": "Details of one workout: start/end, duration, distance, calories and each exercise with pace, speed or sets (reps × weight). Without code: the latest workout.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "Workout code from list_workouts (a unique prefix is enough)" },
                    "since": { "type": "string", "description": "Search from this date YYYY-MM-DD; default: the last 365 days" }
                }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        }
    ])
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn bool_arg(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn call_tool(client: &mut Client, name: &str, args: &Value) -> Result<Value> {
    match name {
        "whoami" => {
            let home = client.home_club_uuid()?;
            let home = client.club(&home)?;
            let active = client.club_uuid(None)?;
            let active = if active == home.uuid {
                home.clone()
            } else {
                client.club(&active)?
            };
            let s = &client.session;
            Ok(json!({
                "name": format!("{} {}", s.first_name.as_deref().unwrap_or(""), s.last_name.as_deref().unwrap_or("")).trim(),
                "email": s.username,
                "homeClub": { "uuid": home.uuid, "name": home.name },
                "activeClub": { "uuid": active.uuid, "name": active.name },
            }))
        }
        "list_clubs" => {
            let needle = str_arg(args, "search").map(str::to_lowercase);
            let clubs: Vec<Value> = client
                .clubs()?
                .into_iter()
                .filter(|c| {
                    needle.as_ref().is_none_or(|n| {
                        c.name.to_lowercase().contains(n)
                            || c.address_line().to_lowercase().contains(n)
                    })
                })
                .map(|c| {
                    json!({
                        "uuid": c.uuid,
                        "name": c.name,
                        "address": c.address_line(),
                        "phone": c.phone,
                        "workingHours": c.working_hours,
                        "utilization": c.utilization_line(),
                    })
                })
                .collect();
            Ok(json!({ "count": clubs.len(), "clubs": clubs }))
        }
        "list_classes" => {
            let q = ClassQuery {
                club: str_arg(args, "club").map(str::to_owned),
                from: str_arg(args, "from").map(str::to_owned),
                days: args.get("days").and_then(Value::as_i64),
                search: str_arg(args, "search").map(str::to_owned),
                available: bool_arg(args, "available_only"),
                booked: bool_arg(args, "booked_only"),
            };
            let (club, classes) = ops::list_classes(client, &q)?;
            let list: Vec<Value> = classes.iter().map(|c| c.summary(false)).collect();
            Ok(json!({ "clubUuid": club, "count": list.len(), "classes": list }))
        }
        "get_class" => {
            let id = str_arg(args, "class_id").ok_or_else(|| anyhow!("class_id is missing"))?;
            let club = client.club_uuid(str_arg(args, "club"))?;
            Ok(client.class(&club, id)?.summary(true))
        }
        "my_bookings" => {
            let club = client.club_uuid(str_arg(args, "club"))?;
            let list: Vec<Value> = client
                .bookings(&club)?
                .iter()
                .map(|c| c.summary(false))
                .collect();
            Ok(json!({ "clubUuid": club, "count": list.len(), "bookings": list }))
        }
        "book_class" => {
            let id = str_arg(args, "class_id").ok_or_else(|| anyhow!("class_id is missing"))?;
            let (outcome, c) = ops::book(
                client,
                str_arg(args, "club"),
                id,
                str_arg(args, "spot"),
                bool_arg(args, "waitlist_if_full"),
            )?;
            Ok(json!({
                "outcome": match outcome { BookOutcome::Booked => "booked", BookOutcome::Waitlisted => "waitlisted" },
                "class": c.summary(false),
            }))
        }
        "cancel_class" => {
            let id = str_arg(args, "class_id").ok_or_else(|| anyhow!("class_id is missing"))?;
            let c = ops::cancel(client, str_arg(args, "club"), id)?;
            Ok(json!({ "outcome": "cancelled", "class": c.summary(false) }))
        }
        "list_checkins" => {
            let range = History::new(
                str_arg(args, "since"),
                args.get("days").and_then(Value::as_i64),
            )?;
            let (start, end) = range.local_bounds();
            let list = client.checkins(&start, &end)?;
            Ok(json!({ "count": list.len(), "checkIns": list }))
        }
        "club_news" => {
            let all = bool_arg(args, "include_expired");
            let now = chrono::Local::now();
            let list: Vec<Value> = client
                .club_news()?
                .iter()
                .filter(|n| all || n.end().is_none_or(|e| e > now))
                .map(|n| n.summary())
                .collect();
            Ok(json!({ "count": list.len(), "news": list }))
        }
        "list_workouts" => {
            let range = History::new(
                str_arg(args, "since"),
                args.get("days").and_then(Value::as_i64),
            )?;
            let list: Vec<Value> = ops::workouts(client, &range, bool_arg(args, "include_daily"))?
                .iter()
                .map(|e| e.summary())
                .collect();
            Ok(json!({ "count": list.len(), "workouts": list }))
        }
        "get_workout" => {
            Ok(ops::find_workout(client, str_arg(args, "code"), str_arg(args, "since"))?.details())
        }
        other => Err(anyhow!("unknown tool: {other}")),
    }
}
