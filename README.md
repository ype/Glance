# daily-dashboard

A single-page "whole day at a glance" dashboard, built for an e-ink tablet on
the wall or desk: an old **Onyx Boox Note 3** in my case.

![Dashboard at Boox Note 3 resolution](docs/screenshot.png)

What's on it, top to bottom:

- **Day, date, clock, current weather** (high/low, rain chance, sunset)
- **Now / Next**: what you're in and how long is left, what's next and how
  soon, or "Free"
- **Shape of the day**: a bar from morning to night with your busy blocks and
  a "you are here" marker, plus a summary ("6 events · 5h booked · free from 16:00")
- **Today's agenda**: all-day events as chips; timed events listed (finished
  events collapse into "+N earlier")
- **To do** from a markdown checklist, and a **tomorrow** preview
- **Hourly forecast** for the rest of the day

## How it works

A small Rust server fetches your calendars (private iCal URLs, so no OAuth)
and weather (Open-Meteo, no API key), and serves one HTML page. The tablet
just shows that page in a fullscreen browser.

The page is built for e-ink:

- Black on white, a few greys, thick strokes, no animation.
- **It redraws only when something changes.** The page checks
  `/api/version` every `poll_seconds`. The version is a hash of everything on
  screen except the ticking clock, so a full reload (with its e-ink flash)
  only happens when your data changes or an event starts or ends. The clock
  and "in 12 min" countdowns update in place once a minute.
- Uses the server's clock, so a drifting tablet clock doesn't matter.
- If a calendar or the weather can't be fetched, the last good data stays
  on screen and a small note appears in the footer.
- Written in ES5 JavaScript with conservative CSS, so the Note 3's old
  Android 9 WebView can run it.

## Quick start

```sh
cargo run --release -- --demo          # sample data → http://localhost:8080
```

With your own data:

```sh
cp config.example.yaml config.yaml     # then edit: timezone, location, calendars
cp tasks.example.md tasks.md           # optional
cargo run --release                    # serves on 0.0.0.0:8080
```

Other commands:

```sh
daily-dashboard render out.html                     # fetch once, write the page to a file
daily-dashboard --demo render out.html --at 2026-11-17T10:40
```

Add `?at=2026-11-17T10:40` to the page URL to preview a given time of day.
`/api/view` returns the data behind the page as JSON.

### Calendar URLs

Each calendar needs its private iCal (`.ics`) address:

| Provider | Where |
|---|---|
| Google | Calendar settings → pick the calendar → *Integrate calendar* → **Secret address in iCal format** |
| Outlook / M365 | Settings → Calendar → Shared calendars → **Publish a calendar** → ICS link |
| iCloud | Calendar app → share icon on the calendar → **Public Calendar** (a `webcal://` link works) |
| Fastmail / Proton | Calendar settings → share / export → iCal link |

These URLs are secrets. `config.yaml` is gitignored, and you can write
`url: ${WORK_ICS}` to read a URL from an environment variable. URLs are never
written to logs.

Recurring events, exceptions, moved instances, all-day and multi-day events,
and Outlook's Windows timezone names are all handled. If the same meeting
appears in two calendars, it's shown once.

### Tasks

Point `tasks.file` at any markdown file: `- [ ] open`, `- [x] done` (hidden),
`- [ ] ! pinned`. It's re-read on every request, so syncing it with
Syncthing, Dropbox or an Obsidian vault on the server shows edits on the next
refresh.

## Running it

Run it on any always-on machine on your network: a Raspberry Pi, a NAS, or a
home server.

**Binary + systemd** (e.g. on a Pi; build natively there with `cargo build --release`):
see [`deploy/daily-dashboard.service`](deploy/daily-dashboard.service).

**Docker:**

```sh
docker build -t daily-dashboard .
docker run -d --restart unless-stopped -p 8080:8080 \
  -v "$PWD:/data" -e TZ=Europe/London daily-dashboard
```

(`/data` must contain `config.yaml` and, optionally, `tasks.md`.)

## Setting up the Boox Note 3

1. **Keep it awake.** Settings → Power: set *Auto sleep* and *Power off* to
   **Never**. Keep it on a charger, since it never sleeps.
2. **Install a kiosk browser.** I recommend
   [Fully Kiosk Browser](https://www.fully-kiosk.com/) (from Google Play or
   as an APK). Set *Start URL* to `http://<server-ip>:8080`, and turn on
   *Keep screen on*, *Fullscreen*, *Hide status/navigation bar* and *Launch
   on boot*. The built-in NeoBrowser also works, but it doesn't run fullscreen.
3. **Tune the e-ink mode** for that app (long-press the app icon, or use E-Ink
   Center → App optimization): **Normal / HD** refresh mode gives the
   sharpest text. Turn on *full refresh every N pages* if ghosting builds up.
   The page also does a full reload every 6 hours.
4. **Disable the front light**. The page is black on white, so ambient light
   is enough.
5. Stand it in portrait. The layout scales with the screen width, so other
   portrait tablets work too.

## Development

```sh
cargo test             # iCal parsing/recurrence, view logic, config, weather parsing
cargo clippy --all-targets
```

`docs/screenshot.js` renders the page at the Note 3's 1404×1872 resolution
with Playwright.

Code map: `src/ical.rs` (iCal parsing and recurrence expansion), `src/weather.rs`,
`src/tasks.rs`, `src/view.rs` (decides what's on screen and when it changes),
`src/server.rs` (HTTP and background refresh), `templates/dashboard.html`
(layout, icons, client-side clock).
