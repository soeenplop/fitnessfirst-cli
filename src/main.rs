mod api;
mod mcp;
mod models;
mod ops;
mod output;
mod session;

use std::io::{self, IsTerminal, Write};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use serde_json::json;

use crate::{
    api::Client,
    models::GroupXClass,
    ops::{BookOutcome, ClassQuery, History},
    output::Format,
    session::{Credentials, ENV_CLUB, ENV_PASSWORD, ENV_USER, Session},
};

const ENV_FORMAT: &str = "FITNESSFIRST_FORMAT";

/// Fitness First (Germany) from the command line: clubs, classes, bookings, activity.
#[derive(Parser)]
#[command(name = "fitnessfirst", version, about)]
struct Cli {
    /// Output format
    #[arg(long, global = true, value_enum, env = ENV_FORMAT, default_value = "human-readable")]
    format: Format,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Log in with e-mail and password (the password is stored in the OS keychain).
    ///
    /// The password is read from $FITNESSFIRST_PASSWORD or prompted for interactively.
    Login {
        /// E-mail address
        #[arg(short, long, env = ENV_USER)]
        user: Option<String>,
        /// Do not store the password in the keychain
        #[arg(long)]
        no_store: bool,
    },
    /// Log out and delete stored credentials
    Logout,
    /// Show the logged-in user
    Whoami,
    /// Clubs
    #[command(subcommand)]
    Clubs(ClubsCmd),
    /// Classes
    #[command(subcommand)]
    Classes(ClassesCmd),
    /// Book a class
    Book {
        /// Class id (from `classes list`)
        class_id: String,
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        #[arg(short, long)]
        club: Option<String>,
        /// Spot number for classes with spot selection
        #[arg(long)]
        spot: Option<String>,
        /// Join the waitlist if the class is full
        #[arg(short, long)]
        waitlist_if_full: bool,
    },
    /// Cancel a booking or leave the waitlist
    Cancel {
        class_id: String,
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        #[arg(short, long)]
        club: Option<String>,
    },
    /// Your upcoming bookings
    Bookings {
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        #[arg(short, long)]
        club: Option<String>,
    },
    /// Your gym check-ins
    Checkins {
        /// Start date (YYYY-MM-DD); overrides --days
        #[arg(long)]
        since: Option<String>,
        /// Number of days back from today
        #[arg(short, long, default_value_t = 30)]
        days: i64,
    },
    /// News from your clubs
    News {
        /// Include expired news
        #[arg(short, long)]
        all: bool,
    },
    /// Your workouts (including ones synced from connected apps)
    #[command(args_conflicts_with_subcommands = true)]
    Workouts {
        #[command(subcommand)]
        show: Option<WorkoutsCmd>,
        /// Start date (YYYY-MM-DD); overrides --days
        #[arg(long)]
        since: Option<String>,
        /// Number of days back from today
        #[arg(short, long, default_value_t = 30)]
        days: i64,
        /// Include the daily activity summaries synced from health apps
        #[arg(long)]
        daily: bool,
    },
    /// Start the MCP server on stdio
    Mcp,
}

#[derive(Subcommand)]
enum ClubsCmd {
    /// List all clubs
    List {
        /// Filter by name or address
        #[arg(short, long)]
        search: Option<String>,
    },
    /// Show club details
    Show {
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        club: Option<String>,
    },
}

#[derive(Subcommand)]
enum WorkoutsCmd {
    /// Show workout details (default: your latest workout)
    Show {
        /// Workout id or a unique prefix of it (from `workouts`)
        id: Option<String>,
        /// Search from this date (YYYY-MM-DD); default: the last 365 days
        #[arg(long)]
        since: Option<String>,
    },
}

#[derive(Subcommand)]
enum ClassesCmd {
    /// Show the class schedule
    List {
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        #[arg(short, long)]
        club: Option<String>,
        /// Start date (YYYY-MM-DD, today, tomorrow)
        #[arg(short, long)]
        from: Option<String>,
        /// Number of days
        #[arg(short, long, default_value_t = 7)]
        days: i64,
        /// Filter by class name, instructor or category
        #[arg(short, long)]
        search: Option<String>,
        /// Only bookable classes with free spots
        #[arg(short, long)]
        available: bool,
    },
    /// Show class details
    Show {
        class_id: String,
        /// Club uuid (see `clubs list`); defaults to $FITNESSFIRST_CLUB, then your home club
        #[arg(short, long)]
        club: Option<String>,
    },
}

fn main() {
    let _ = dotenvy::dotenv();
    output::init_colors();
    let cli = Cli::parse();
    let format = cli.format;
    if let Err(e) = run(cli) {
        output::print_error(format, &e);
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let mut client = Client::new(Session::load()?)?;
    let format = cli.format;

    match cli.command {
        Command::Mcp => mcp::serve(client),
        Command::Login { user, no_store } => login(&mut client, user, no_store, format),
        Command::Logout => {
            let username = client.session.username.clone();
            client.logout()?;
            if let Some(u) = username {
                Credentials::delete_from_keychain(&u);
            }
            match format {
                Format::Json => output::print_json(&json!({ "loggedOut": true })),
                Format::HumanReadable => output::success("Logged out"),
            }
            Ok(())
        }
        cmd => {
            let r = command(&mut client, cmd, format);
            client.session.save()?;
            r
        }
    }
}

fn login(client: &mut Client, user: Option<String>, no_store: bool, format: Format) -> Result<()> {
    let username = match user.or_else(|| client.session.username.clone()) {
        Some(u) => u,
        None => prompt("E-mail: ")?,
    };
    // Deliberately no `--password` flag: arguments leak into shell history and `ps`.
    let password = match std::env::var(ENV_PASSWORD).ok().filter(|p| !p.is_empty()) {
        Some(p) => p,
        None if io::stdin().is_terminal() => rpassword::prompt_password("Password: ")?,
        None => bail!("password missing (not interactive) – set {ENV_PASSWORD}"),
    };
    let creds = Credentials { username, password };
    let home_club = client.login(&creds)?;
    if !no_store && let Err(e) = creds.store_in_keychain() {
        output::warn(&format!(
            "could not store the password ({e:#}); automatic re-login will only work via {ENV_PASSWORD}"
        ));
    }
    let s = &client.session;
    let name = full_name(s);
    match format {
        Format::Json => output::print_json(&json!({
            "loggedIn": true, "name": name, "email": s.username, "uuid": s.uuid, "homeClub": home_club,
        })),
        Format::HumanReadable => output::success(&format!(
            "Logged in as {} – home club: {}",
            console::style(name).bold(),
            home_club.as_deref().unwrap_or("?")
        )),
    }
    Ok(())
}

fn full_name(s: &Session) -> String {
    format!(
        "{} {}",
        s.first_name.as_deref().unwrap_or(""),
        s.last_name.as_deref().unwrap_or("")
    )
    .trim()
    .to_owned()
}

fn prompt(label: &str) -> Result<String> {
    if !io::stdin().is_terminal() {
        bail!("{label}missing (not interactive) – pass --user or set {ENV_USER}");
    }
    print!("{label}");
    io::stdout().flush()?;
    let mut s = String::new();
    io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_owned())
}

fn summaries(classes: &[GroupXClass], details: bool) -> serde_json::Value {
    json!(
        classes
            .iter()
            .map(|c| c.summary(details))
            .collect::<Vec<_>>()
    )
}

fn command(client: &mut Client, cmd: Command, format: Format) -> Result<()> {
    let json = format == Format::Json;
    match cmd {
        Command::Whoami => {
            let home = client.home_club_uuid()?;
            let home = client.club(&home)?;
            let active = client.club_uuid(None)?;
            let active = if active == home.uuid {
                home.clone()
            } else {
                client.club(&active)?
            };
            let s = &client.session;
            if json {
                output::print_json(&json!({
                    "email": s.username, "firstName": s.first_name, "lastName": s.last_name, "uuid": s.uuid,
                    "homeClub": { "uuid": home.uuid, "name": home.name },
                    "activeClub": { "uuid": active.uuid, "name": active.name },
                }));
            } else {
                output::whoami(&output::WhoAmI {
                    name: full_name(s),
                    email: s.username.as_deref().unwrap_or(""),
                    home: &home,
                    active: &active,
                    active_source: ENV_CLUB,
                });
            }
        }

        Command::Clubs(ClubsCmd::List { search }) => {
            let needle = search.map(|s| s.to_lowercase());
            let clubs: Vec<_> = client
                .clubs()?
                .into_iter()
                .filter(|c| {
                    needle.as_ref().is_none_or(|n| {
                        c.name.to_lowercase().contains(n)
                            || c.address_line().to_lowercase().contains(n)
                    })
                })
                .collect();
            if json {
                output::print_json(&serde_json::to_value(&clubs)?);
            } else {
                output::clubs(&clubs);
            }
        }
        Command::Clubs(ClubsCmd::Show { club }) => {
            // Where the club came from, so the default club is recognizable as such.
            let source = match &club {
                Some(_) => "argument",
                None if std::env::var(ENV_CLUB).is_ok_and(|v| !v.trim().is_empty()) => "env",
                None => "home",
            };
            let uuid = client.club_uuid(club.as_deref())?;
            let c = client.club(&uuid)?;
            if json {
                let mut v = serde_json::to_value(&c)?;
                v["source"] = source.into();
                output::print_json(&v);
            } else {
                let note = match source {
                    "env" => Some(format!("default club via {ENV_CLUB}")),
                    "home" => Some("default club: your home club".to_owned()),
                    _ => None,
                };
                output::club(&c, note.as_deref());
            }
        }

        Command::Classes(ClassesCmd::List {
            club,
            from,
            days,
            search,
            available,
        }) => {
            let q = ClassQuery {
                club,
                from,
                days: Some(days),
                search,
                available,
                booked: false,
            };
            let (_, classes) = ops::list_classes(client, &q)?;
            if json {
                output::print_json(&summaries(&classes, false));
            } else {
                output::classes(&classes);
            }
        }
        Command::Classes(ClassesCmd::Show { class_id, club }) => {
            let club = client.club_uuid(club.as_deref())?;
            let c = client.class(&club, &class_id)?;
            if json {
                output::print_json(&c.summary(true));
            } else {
                output::class(&c);
            }
        }

        Command::Book {
            class_id,
            club,
            spot,
            waitlist_if_full,
        } => {
            let (outcome, c) = ops::book(
                client,
                club.as_deref(),
                &class_id,
                spot.as_deref(),
                waitlist_if_full,
            )?;
            let what = match outcome {
                BookOutcome::Booked => "booked",
                BookOutcome::Waitlisted => "waitlisted",
            };
            if json {
                output::print_json(&json!({ "outcome": what, "class": c.summary(false) }));
            } else {
                let verb = match outcome {
                    BookOutcome::Booked => "Booked",
                    BookOutcome::Waitlisted => "On the waitlist",
                };
                output::success(&format!("{verb}  {}", output::class_line(&c)));
            }
        }
        Command::Cancel { class_id, club } => {
            let c = ops::cancel(client, club.as_deref(), &class_id)?;
            if json {
                output::print_json(&json!({ "outcome": "cancelled", "class": c.summary(false) }));
            } else {
                output::success(&format!("Cancelled  {}", output::class_line(&c)));
            }
        }
        Command::Bookings { club } => {
            let club = client.club_uuid(club.as_deref())?;
            let list = client.bookings(&club)?;
            if json {
                output::print_json(&summaries(&list, false));
            } else if list.is_empty() {
                output::hint("No upcoming bookings.");
            } else {
                output::classes(&list);
            }
        }

        Command::Checkins { since, days } => {
            let range = History::new(since.as_deref(), Some(days))?;
            let (start, end) = range.local_bounds();
            let list = client.checkins(&start, &end)?;
            if json {
                output::print_json(&serde_json::to_value(&list)?);
            } else {
                output::checkins(&list, &range);
            }
        }
        Command::News { all } => {
            let now = chrono::Local::now();
            let list: Vec<_> = client
                .club_news()?
                .into_iter()
                .filter(|n| all || n.end().is_none_or(|e| e > now))
                .collect();
            if json {
                output::print_json(&json!(list.iter().map(|n| n.summary()).collect::<Vec<_>>()));
            } else {
                output::news(&list, all);
            }
        }
        Command::Workouts {
            show: Some(WorkoutsCmd::Show { id, since }),
            ..
        } => {
            let w = ops::find_workout(client, id.as_deref(), since.as_deref())?;
            if json {
                output::print_json(&w.details());
            } else {
                output::workout(&w);
            }
        }
        Command::Workouts {
            show: None,
            since,
            days,
            daily,
        } => {
            let range = History::new(since.as_deref(), Some(days))?;
            let list = ops::workouts(client, &range, daily)?;
            if json {
                output::print_json(&json!(list.iter().map(|e| e.summary()).collect::<Vec<_>>()));
            } else {
                output::workouts(&list, &range, daily);
            }
        }

        Command::Login { .. } | Command::Logout | Command::Mcp => unreachable!(),
    }
    Ok(())
}
