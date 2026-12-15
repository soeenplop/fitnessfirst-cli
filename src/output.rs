//! Console rendering: human-readable tables/blocks or JSON.
//!
//! Colors are used only on a TTY and are disabled by `NO_COLOR`.

use clap::ValueEnum;
use comfy_table::{
    Attribute, Cell, CellAlignment, Color, ContentArrangement, Table, presets::UTF8_FULL_CONDENSED,
};
use console::style;
use serde_json::{Value, json};

use crate::{
    models::{CheckIn, Club, GroupXClass, NewsItem, WorkoutExercise, millis_to_local},
    ops::History,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Tables and formatted text
    #[value(name = "human-readable", alias = "human")]
    HumanReadable,
    /// Machine-readable JSON
    Json,
}

/// Applies `NO_COLOR` (https://no-color.org) to all styled output.
pub fn init_colors() {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }
}

fn colors() -> bool {
    console::colors_enabled()
}

pub fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

pub fn print_error(format: Format, err: &anyhow::Error) {
    match format {
        Format::Json => eprintln!(
            "{}",
            serde_json::to_string_pretty(&json!({ "error": format!("{err:#}") }))
                .unwrap_or_default()
        ),
        Format::HumanReadable => {
            eprintln!("{} {err:#}", style("error:").red().bold().for_stderr())
        }
    }
}

pub fn warn(msg: &str) {
    eprintln!("{} {msg}", style("warning:").yellow().bold().for_stderr());
}

/// Green check mark line, e.g. "✓ Booked …".
pub fn success(msg: &str) {
    println!("{} {msg}", style("✓").green().bold());
}

/// Dim hint on stderr (counts, empty results), so stdout stays clean for piping.
pub fn hint(msg: &str) {
    eprintln!("{}", style(msg).dim().for_stderr());
}

fn table(headers: &[&str]) -> Table {
    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED.with_rounded_corners())
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(
            headers
                .iter()
                .map(|h| Cell::new(h).add_attribute(Attribute::Bold)),
        );
    // Follow console's decision (TTY, NO_COLOR, CLICOLOR_FORCE) so tables and text agree.
    if colors() {
        t.enforce_styling();
    } else {
        t.force_no_tty();
    }
    t
}

fn label(text: &str) -> String {
    format!("{}", style(format!("{text:<14}")).dim())
}

/// Color for a fill ratio: green < 75 %, yellow < 100 %, red when full.
fn fill_color(used: i64, total: i64) -> Color {
    if total <= 0 {
        Color::Reset
    } else if used >= total {
        Color::Red
    } else if used * 4 >= total * 3 {
        Color::Yellow
    } else {
        Color::Green
    }
}

// --------------------------------------------------------------------- user

pub struct WhoAmI<'a> {
    pub name: String,
    pub email: &'a str,
    pub home: &'a Club,
    pub active: &'a Club,
    pub active_source: &'a str,
}

pub fn whoami(w: &WhoAmI) {
    println!(
        "{} {}",
        style(&w.name).bold(),
        style(format!("<{}>", w.email)).dim()
    );
    println!(
        "{}{}  {}",
        label("Home club"),
        w.home.name,
        style(&w.home.uuid).dim()
    );
    if w.active.uuid != w.home.uuid {
        println!(
            "{}{}  {}  {}",
            label("Active club"),
            w.active.name,
            style(&w.active.uuid).dim(),
            style(format!("(via {})", w.active_source)).dim()
        );
    }
}

// --------------------------------------------------------------------- clubs

pub fn clubs(clubs: &[Club]) {
    if clubs.is_empty() {
        hint("No clubs found.");
        return;
    }
    let mut t = table(&["Club", "Address", "Utilization", "UUID"]);
    for c in clubs {
        t.add_row(vec![
            Cell::new(&c.name).add_attribute(Attribute::Bold),
            Cell::new(c.address_line()),
            utilization_cell(c),
            Cell::new(&c.uuid).fg(Color::DarkGrey),
        ]);
    }
    println!("{t}");
    hint(&plural(clubs.len(), "club"));
}

fn utilization_cell(c: &Club) -> Cell {
    let Some(u) = &c.utilization else {
        return Cell::new("–");
    };
    match (u.used_capacity, u.total_capacity) {
        (Some(used), Some(total)) if total > 0 => {
            let pct = used * 100 / total;
            Cell::new(format!("{used}/{total} ({pct} %)"))
                .fg(fill_color(used.into(), total.into()))
                .set_alignment(CellAlignment::Right)
        }
        _ => Cell::new("–"),
    }
}

/// `note` is shown next to the name, e.g. to mark the default club.
pub fn club(c: &Club, note: Option<&str>) {
    match note {
        Some(n) => println!(
            "{}  {}",
            style(&c.name).bold().underlined(),
            style(format!("({n})")).dim()
        ),
        None => println!("{}", style(&c.name).bold().underlined()),
    }
    println!("{}{}", label("Address"), c.address_line());
    if let Some(p) = c.phone.as_deref().filter(|p| !p.trim().is_empty()) {
        println!("{}{p}", label("Phone"));
    }
    if let Some(e) = &c.email {
        println!("{}{e}", label("E-mail"));
    }
    if let Some(u) = &c.url {
        println!("{}{u}", label("Web"));
    }
    if let Some(u) = c.utilization_line() {
        println!("{}{u}", label("Utilization"));
    }
    println!("{}{}", label("UUID"), style(&c.uuid).dim());
    if let Some(h) = &c.working_hours {
        println!();
        println!("{}", style("Opening hours").bold());
        for (key, name) in [
            ("Mon", "Monday"),
            ("Tue", "Tuesday"),
            ("Wed", "Wednesday"),
            ("Thu", "Thursday"),
            ("Fri", "Friday"),
            ("Sat", "Saturday"),
            ("Sun", "Sunday"),
        ] {
            if let Some(t) = h.get(key) {
                println!("  {}{t}", label(name));
            }
        }
    }
}

// --------------------------------------------------------------------- classes

pub fn classes(classes: &[GroupXClass]) {
    if classes.is_empty() {
        hint("No classes found.");
        return;
    }
    let mut first = true;
    for day in classes.chunk_by(|a, b| a.start().date_naive() == b.start().date_naive()) {
        if !first {
            println!();
        }
        first = false;
        println!(
            "{}",
            style(day[0].start().format("%A, %Y-%m-%d")).bold().cyan()
        );
        let mut t = table(&[
            "Time",
            "Class",
            "Instructor",
            "Room",
            "Spots",
            "Status",
            "ID",
        ]);
        for c in day {
            t.add_row(vec![
                Cell::new(format!(
                    "{}–{}",
                    c.start().format("%H:%M"),
                    c.end().format("%H:%M")
                )),
                Cell::new(c.brief.name.trim()).add_attribute(Attribute::Bold),
                Cell::new(instructor(c)),
                Cell::new(room(c)),
                spots_cell(c),
                status_cell(c),
                Cell::new(&c.brief.id).fg(Color::DarkGrey),
            ]);
        }
        println!("{t}");
    }
    hint(&plural(classes.len(), "class"));
}

fn instructor(c: &GroupXClass) -> &str {
    c.brief
        .instructor
        .as_ref()
        .and_then(|i| i.full_name.as_deref())
        .unwrap_or("")
}

fn room(c: &GroupXClass) -> String {
    c.details
        .as_ref()
        .and_then(|d| d.room.as_ref())
        .and_then(|r| r.label())
        .unwrap_or_default()
}

fn spots_cell(c: &GroupXClass) -> Cell {
    match (c.brief.total_booked, c.brief.max_capacity) {
        (Some(b), Some(m)) => Cell::new(format!("{b}/{m}"))
            .fg(fill_color(b, m))
            .set_alignment(CellAlignment::Right),
        _ => Cell::new("–").set_alignment(CellAlignment::Right),
    }
}

fn status_cell(c: &GroupXClass) -> Cell {
    if c.brief.cancelled.unwrap_or(false) {
        Cell::new("cancelled")
            .fg(Color::DarkGrey)
            .add_attribute(Attribute::CrossedOut)
    } else if c.is_booked() {
        Cell::new("✓ booked")
            .fg(Color::Green)
            .add_attribute(Attribute::Bold)
    } else if c.is_waitlisted() {
        let pos = c
            .attendee_details
            .as_ref()
            .and_then(|a| a.waitlist_position)
            .map(|p| format!(" #{p}"))
            .unwrap_or_default();
        Cell::new(format!("waitlist{pos}")).fg(Color::Yellow)
    } else if c.is_full() {
        Cell::new("full").fg(Color::Red)
    } else {
        Cell::new("")
    }
}

fn status_text(c: &GroupXClass) -> String {
    let s = c.status();
    match s {
        "booked" => format!("{}", style("✓ booked").green().bold()),
        "waitlisted" => format!("{}", style("waitlist").yellow()),
        "full" => format!("{}", style("full").red()),
        "cancelled" => format!("{}", style("cancelled").dim().strikethrough()),
        _ => format!("{}", style("open").green()),
    }
}

pub fn class(c: &GroupXClass) {
    println!("{}", style(c.brief.name.trim()).bold().underlined());
    println!(
        "{}{} – {}",
        label("When"),
        c.start().format("%A, %Y-%m-%d %H:%M"),
        c.end().format("%H:%M")
    );
    let instructor = instructor(c);
    if !instructor.is_empty() {
        println!("{}{instructor}", label("Instructor"));
    }
    let room = room(c);
    if !room.is_empty() {
        println!("{}{room}", label("Room"));
    }
    if let Some(a) = c
        .brief
        .activity
        .as_ref()
        .and_then(|a| a.description.as_deref())
    {
        println!("{}{a}", label("Category"));
    }
    println!(
        "{}{}  {}",
        label("Spots"),
        c.capacity_line(),
        status_text(c)
    );
    println!(
        "{}{}/{}",
        label("Waitlist"),
        c.brief.waitlist_booked.unwrap_or(0),
        c.brief.waitlist_capacity.unwrap_or(0)
    );
    if let Some(d) = &c.details {
        if let Some(t) = d.booking_window_start {
            println!(
                "{}{}",
                label("Booking opens"),
                millis_to_local(t).format("%Y-%m-%d %H:%M")
            );
        }
        if let Some(t) = d.cancellation_window_end {
            println!(
                "{}{}",
                label("Cancel until"),
                millis_to_local(t).format("%Y-%m-%d %H:%M")
            );
        }
    }
    if let Some(a) = c
        .attendee_details
        .as_ref()
        .filter(|a| !a.available_actions.is_empty())
    {
        println!(
            "{}{}",
            label("Actions"),
            a.available_actions.join(", ").to_lowercase()
        );
    }
    println!("{}{}", label("ID"), style(&c.brief.id).dim());
    if let Some(desc) = c.details.as_ref().and_then(|d| d.description.as_deref()) {
        let text = desc.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            println!();
            println!("{}", textwrap(&text, 80));
        }
    }
}

/// One-line class reference for confirmations.
pub fn class_line(c: &GroupXClass) -> String {
    format!(
        "{}  {}  {}",
        c.start().format("%a %Y-%m-%d %H:%M"),
        style(c.brief.name.trim()).bold(),
        style(c.capacity_line()).dim()
    )
}

/// Minimal greedy word wrap.
fn textwrap(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut line_len = 0;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if line_len > 0 && line_len + 1 + len > width {
            out.push('\n');
            line_len = 0;
        } else if line_len > 0 {
            out.push(' ');
            line_len += 1;
        }
        out.push_str(word);
        line_len += len;
    }
    out
}

fn plural(n: usize, noun: &str) -> String {
    match (n, noun.ends_with('s')) {
        (1, _) => format!("1 {noun}"),
        (_, true) => format!("{n} {noun}es"),
        _ => format!("{n} {noun}s"),
    }
}

// --------------------------------------------------------------------- activity

fn range_line(range: &History) -> String {
    format!(
        "{} – {}",
        range.start.format("%Y-%m-%d"),
        range.end.format("%Y-%m-%d")
    )
}

pub fn checkins(list: &[CheckIn], range: &History) {
    if list.is_empty() {
        hint(&format!("No check-ins between {}.", range_line(range)));
        return;
    }
    let mut t = table(&["Date", "Time", "Club"]);
    for c in list {
        let (date, time) = c
            .local()
            .map(|d| {
                (
                    d.format("%a %Y-%m-%d").to_string(),
                    d.format("%H:%M").to_string(),
                )
            })
            .unwrap_or_else(|| (c.check_in_date.clone(), String::new()));
        t.add_row(vec![
            Cell::new(date),
            Cell::new(time),
            Cell::new(&c.club).add_attribute(Attribute::Bold),
        ]);
    }
    println!("{t}");
    let weeks = ((range.end - range.start).num_days() as f64 / 7.0).max(1.0);
    hint(&format!(
        "{} in {} (Ø {:.1} per week)",
        plural(list.len(), "check-in"),
        range_line(range),
        list.len() as f64 / weeks
    ));
}

pub fn news(list: &[NewsItem], all: bool) {
    if list.is_empty() {
        hint(if all {
            "No news."
        } else {
            "No current news (use --all for expired ones)."
        });
        return;
    }
    for (i, n) in list.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let when = match (n.start(), n.end()) {
            (Some(s), Some(e)) => format!("{} – {}", s.format("%Y-%m-%d"), e.format("%Y-%m-%d")),
            (Some(s), None) => format!("since {}", s.format("%Y-%m-%d")),
            _ => String::new(),
        };
        println!(
            "{}  {}",
            style(n.title.trim()).bold().cyan(),
            style(when).dim()
        );
        let text = n.text();
        for line in text.lines() {
            println!("{}", textwrap(line, 80));
        }
        if let Some(u) = n.url() {
            println!("{}", style(u).underlined());
        }
    }
    hint(&format!("\n{}", plural(list.len(), "news item")));
}

pub fn workouts(list: &[WorkoutExercise], range: &History, daily: bool) {
    if list.is_empty() {
        hint(&format!("No workouts between {}.", range_line(range)));
        return;
    }
    let mut t = table(&[
        "Date", "Time", "Activity", "Duration", "Distance", "kcal", "Source",
    ]);
    for e in list {
        let (date, time) = e
            .completed()
            .map(|d| {
                (
                    d.format("%a %Y-%m-%d").to_string(),
                    d.format("%H:%M").to_string(),
                )
            })
            .unwrap_or_default();
        let name = Cell::new(e.name());
        let name = if e.is_daily_routine() {
            name.fg(Color::DarkGrey)
        } else {
            name.add_attribute(Attribute::Bold)
        };
        t.add_row(vec![
            Cell::new(date),
            Cell::new(if e.is_daily_routine() {
                String::new()
            } else {
                time
            }),
            name,
            Cell::new(e.duration_secs().map(duration).unwrap_or_default())
                .set_alignment(CellAlignment::Right),
            Cell::new(
                e.distance_km()
                    .map(|d| format!("{d:.2} km"))
                    .unwrap_or_default(),
            )
            .set_alignment(CellAlignment::Right),
            Cell::new(e.calories().map(|c| c.to_string()).unwrap_or_default())
                .set_alignment(CellAlignment::Right),
            Cell::new(e.source().unwrap_or("")).fg(Color::DarkGrey),
        ]);
    }
    println!("{t}");
    let real: Vec<_> = list.iter().filter(|e| !e.is_daily_routine()).collect();
    let secs: i64 = real.iter().filter_map(|e| e.duration_secs()).sum();
    let km: f64 = real.iter().filter_map(|e| e.distance_km()).sum();
    let mut summary = format!(
        "{} in {} · {} total",
        plural(real.len(), "workout"),
        range_line(range),
        duration(secs)
    );
    if km > 0.0 {
        summary.push_str(&format!(" · {km:.1} km"));
    }
    if !daily {
        summary.push_str(" (--daily adds daily activity summaries)");
    }
    hint(&summary);
}

/// `1:02:51` or `48:05`.
fn duration(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
