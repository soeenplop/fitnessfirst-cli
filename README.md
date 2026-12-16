# Fitness First CLI and MCP server

Unofficial CLI and MCP server for Fitness First (Germany): clubs, class schedules, booking and cancelling, check-ins, club news and workouts.

```sh
cargo install --path .
```

## Usage

```sh
fitnessfirst login                              # once; the password goes to the OS keychain
fitnessfirst clubs list -s berlin               # find your club's uuid
fitnessfirst classes list -s hyrox -d 3         # upcoming Hyrox classes at your home club
fitnessfirst book 1247597710:3393817565         # book by class id
fitnessfirst workouts -d 7                      # last week's workouts
```

### Account

| Command | Description |
|---|---|
| `login [-u EMAIL] [--no-store]` | Log in; prompts for the password and stores it in the OS keychain |
| `logout` | Log out and remove the stored password |
| `whoami` | Show your account, home club and active club |

### Clubs

| Command | Description |
|---|---|
| `clubs list [-s TEXT]` | All clubs with address, current utilization and uuid |
| `clubs show [CLUB-UUID]` | Address, contact and opening hours; without uuid the default club |

### Classes & bookings

| Command | Description |
|---|---|
| `classes list [-c CLUB] [-f DATE] [-d DAYS] [-s TEXT] [-a]` | Class schedule, grouped by day |
| `classes show <CLASS-ID> [-c CLUB]` | Details, booking and cancellation windows |
| `book <CLASS-ID> [-c CLUB] [--spot N] [-w]` | Book a class |
| `cancel <CLASS-ID> [-c CLUB]` | Cancel a booking or leave the waitlist |
| `bookings [-c CLUB]` | Your upcoming bookings |

### Activity & news

| Command | Description |
|---|---|
| `checkins [--since DATE] [-d DAYS]` | Your club check-ins, with visits per week |
| `workouts [--since DATE] [-d DAYS] [--daily]` | Logged workouts: connected apps (Apple Health etc.), EGYM machines, manual entries |
| `workouts show [ID] [--since DATE]` | Workout details: pace, speed, exercises with sets; without id the latest |
| `news [-a]` | Current news from your clubs |

### Options

| Option | Description |
|---|---|
| `-c, --club <UUID>` | Club from `clubs list`; defaults to `FITNESSFIRST_CLUB`, then your home club |
| `-s, --search <TEXT>` | Filter by name/address (clubs) or class name, instructor, category (classes) |
| `-f, --from <DATE>` | Start date: `today` (default), `tomorrow` or `YYYY-MM-DD` |
| `-d, --days <N>` | Number of days to show: ahead for classes (default 7), back for activity (default 30) |
| `--since <DATE>` | Activity start date `YYYY-MM-DD`; overrides `--days` |
| `--daily` | Include the daily activity summaries synced from health apps |
| `-a, --available` / `-a, --all` | Only classes that can still be booked / include expired news |
| `--spot <N>` | Spot number for classes with spot selection |
| `-w, --waitlist-if-full` | Join the waitlist if the class is full |
| `-u, --user <EMAIL>` | Login e-mail |
| `--no-store` | Don't store the password in the keychain |
| `--format <FORMAT>` | `human-readable` (default) or `json`, for every command |

Class ids (e.g. `1247597710:3393817565`) are shown in the last column of `classes list`.

## Configuration

Environment variables (also read from `.env`):

| Variable | Purpose |
|---|---|
| `FITNESSFIRST_USER`, `FITNESSFIRST_PASSWORD` | Credentials for non-interactive login and automatic re-login |
| `FITNESSFIRST_CLUB` | Default club uuid |
| `FITNESSFIRST_FORMAT` | `human-readable` (default) or `json` |
| `FITNESSFIRST_BASE_URL` | Backend, default `https://fitnessfirst.netpulse.com` |

The app is built on EGYM's Netpulse platform, so other EGYM-branded gym apps might work by changing `FITNESSFIRST_BASE_URL`. This is untested.

## MCP server

```sh
claude mcp add fitnessfirst -- fitnessfirst mcp
```

Tools: `whoami`, `list_clubs`, `list_classes`, `get_class`, `my_bookings`, `book_class`, `cancel_class`, `list_checkins`, `club_news`, `list_workouts`, `get_workout`. Run `fitnessfirst login` first.

---

Not affiliated with Fitness First or EGYM.
