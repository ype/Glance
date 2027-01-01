# Glance

**Your whole day at a glance, on an e-ink screen, or any screen.**

Glance turns an old tablet into a calm, always-on display for the wall
or desk: your calendar, reminders, weather and to-dos on one page that only
redraws when something changes. It was built for an **Onyx Boox Note 3** and
runs as an app directly on it, with no other computer needed. It works just as
well on other e-ink tablets, colour e-ink, an old Android tablet or phone, an
iPad, or a monitor driven by a Raspberry Pi: see [Supported screens](#supported-screens).

![Glance at Boox Note 3 resolution](docs/screenshot.png)

From top to bottom: date, clock and weather; **now / next**; the shape of your
day as a bar with a "you are here" marker (and, if you like, a little pixel-art
pig walking along it); today's agenda; to-dos or reminders; tomorrow; and an
hourly forecast. Each part is a panel from an **integration**, and you choose
which panels go where. Most additions need **no code at all**: pick a
[recipe](examples/recipes) in Settings, or point the `http`, `rss` or `push`
integrations at any API, feed or phone automation. When you need a bit of
logic, a few lines of script do it, and you can write them on the tablet.
Anything more involved takes one Rust file and a template.

## Two ways to run it

**A. As an app on the tablet (recommended).** The APK contains all of
Glance: a small Rust server plus a fullscreen, always-on view of it. No other
computer is needed.

**B. As a server on your network** (a Pi, NAS or home server), with any
tablet's browser pointed at it. This is handy if you want to drive several
screens.

Both run the same code and use the same config.

## Supported screens

The page draws itself for the screen it's on. It has three looks: black and
white for **e-ink**, black text with colour accents for **colour e-ink**, and
full **colour** with an optional dark theme for LCD/OLED screens. Calendars get
their own colours on colour screens.

![The same day on e-ink, colour e-ink, and a colour screen in light and dark](docs/screens.png)

| Screen | How | Look |
| --- | --- | --- |
| Boox, Bigme, Meebook, Likebook, PocketBook, Hisense A-series… (Android e-ink) | the app (Android 6+) | e-ink, picked automatically |
| Colour e-ink: Boox "C" and Color models, Bigme Color, PocketBook Color… | the app | colour e-ink, picked automatically |
| Any Android tablet or phone | the app | colour |
| iPad, iPhone, Fire tablet | a server, then Safari/Silk → *Add to Home Screen* | colour |
| Monitor or TV, Raspberry Pi touchscreen | a server, then a kiosk browser | colour |
| Jailbroken Kindle, Kobo, ESP32 e-paper boards | a server with Chromium sends them [a picture of the page](docs/screens.md#kindle-kobo-and-e-paper-boards-the-dashboard-as-a-picture) | e-ink, 1–8 bit grey or colour |

The automatic choice can always be overridden in **Settings → Screen**, for
one device or for all of them (or by hand: `display:` in the config, or
`?screen=color` in a screen's address). Phones, tablets, 16:9 monitors and 800×480 screens all get a layout
that fits, in portrait or landscape. See [docs/screens.md](docs/screens.md)
for themes, the night-time dark mode, iPad and Raspberry Pi kiosk setup.

---

## A. Install on an Android tablet

These steps use the Boox Note 3, the device Glance was built on. Other
Android tablets and phones work the same way; skip the Boox-only settings.

1. **Get the APK.** Download `glance-<version>.apk` from the latest
   [release](https://github.com/ype/Glance/releases/latest), or build it
   yourself (see [Building](#building)).
2. **Install it.** Copy the APK to the Boox over USB, or open its download
   link in the Boox browser. Tap it and allow installing from that source
   when asked.
3. **Open *Glance*.** It starts with demo data, so you can see the
   layout straight away.
4. **Set it up.** Tap **Settings** at the bottom right. The page shows an
   address like `http://192.168.1.23:8080/settings?token=…`. Open it on your
   laptop: editing is much easier there than on e-ink. Add your calendar
   links and location, remove `demo: true`, and press **Save**. The tablet
   updates immediately.
5. **Make the Boox behave like a wall display:**
   - Settings → Power: set *Auto sleep* and *Power off* to **Never**, and
     keep it on a charger.
   - E-Ink Center → App optimization → *Glance*: **Normal/HD**
     refresh mode gives the sharpest text. Turn on periodic full refresh if
     ghosting builds up. The page also does a full redraw every 6 hours.
   - Turn the front light off. The page is black on white.

The app keeps the screen on, hides the system bars, and reopens itself after
a reboot. Back returns from Settings to the dashboard.

**Portrait or landscape:** the app follows the Boox's rotation (the rotate
button in the control centre, or the sensor), and respects the rotation lock.
In landscape, now/next and the day bar sit on the left with to-dos and
tomorrow side by side under them; the agenda and hourly forecast take the
right column. Text stays the same size in both orientations.

Your config lives in the app's private storage. Uninstalling the app deletes
it, so keep a copy of anything you've typed in.

## B. Run as a server

```sh
cargo run --release -- --demo                          # sample data on http://localhost:8080
cargo run --release -- init --timezone Europe/London   # writes config.yaml
cargo run --release                                    # serves your config
```

Or use Docker (`/data` must contain `config.yaml`):

```sh
docker build -t glance .
docker run -d --restart unless-stopped -p 8080:8080 -v "$PWD:/data" glance
```

There's also a systemd unit in [`deploy/`](deploy/glance.service).
Point the tablet's browser, or a kiosk browser like Fully Kiosk, at
`http://<server>:8080/?token=<your token>`.

Other commands: `glance integrations` lists the integrations with
example config. `glance render out.html --at 2026-11-17T10:40` writes
the page for a given time. `/api/view` returns the page's data as JSON.

---

## Configuration

Everything is in one YAML file. See [`config.example.yaml`](config.example.yaml).
On the tablet you edit it on the Settings page, which checks it before saving:
a broken config is never applied.

```yaml
timezone: Europe/London
place: London
token: some-long-random-string      # needed by other machines (once; then a cookie)
display:                            # optional; see docs/screens.md
  screen: color                     # eink | color-eink | color (unset: the app guesses)
  theme: auto                       # light | dark | auto (dark at night)

layout:                             # <integration id> or <id>.<panel>
  header: [weather.now]
  hero: [calendar.focus]
  timeline: [calendar.daybar]
  main: [calendar.agenda]
  side: [tasks.list, calendar.tomorrow, weather.tomorrow]
  strip: [weather.hourly]

integrations:
  - type: calendar
    feeds:
      - name: Personal
        url: https://calendar.google.com/calendar/ical/.../basic.ics
        color: green                # on colour screens (optional)
  - type: weather
    latitude: 51.5072
    longitude: -0.1276
  - type: tasks
    items: ["! Pinned", "Something else"]
```

### Integrations

| type | panels | notes |
|---|---|---|
| `calendar` | `focus`, `daybar`, `agenda`, `tomorrow` | Private iCal links (no OAuth). Handles recurring events, exceptions, moved instances, all-day and multi-day events, DST, and Outlook's timezone names; merges duplicates across calendars. If one feed fails, the others keep working. |
| `weather` | `now`, `hourly`, `tomorrow` | Open-Meteo, no API key. |
| `tasks` | `list` | `items:` in the config, or a markdown checklist `file:` (`- [ ] todo`, `- [ ] ! pinned`). |
| `bluesky` | `feed` | Recent posts from `accounts:` or a `feed:`. Uses the public API, no login. |
| `mail` | `inbox`, `count` | Unread email: how many, who from and the subject. **Gmail** with an [app password](#gmail), or any IMAP mailbox (Fastmail, iCloud, Outlook…). Read-only: nothing is marked as read. |
| `reminders` | `list` | Apple Reminders, sent from your iPhone by a Shortcut. See [iOS Reminders](#ios-reminders). |
| `http` | `main` | **Any JSON API, no code:** pick a value or list with a path like `data.price`. See [Adding things without code](#adding-things-without-code). |
| `rss` | `headlines` | Headlines from RSS or Atom feeds: news, blogs, podcasts, YouTube, GitHub releases. |
| `push` | `main` | Shows text, a number or a list sent by your phone, Home Assistant or a script. |
| `script` | `main` | A few lines of sandboxed [Rhai](https://rhai.rs) for things that need logic: combine APIs, count down, work out bin day. See [Script plugins](#script-plugins). |

Where to find your calendar's iCal link:

| Provider | Where |
|---|---|
| Google | Calendar settings → pick the calendar → *Integrate calendar* → **Secret address in iCal format** |
| Outlook / M365 | Settings → Calendar → Shared calendars → **Publish a calendar** → ICS link |
| iCloud | Calendar app → share icon → **Public Calendar** (`webcal://` works) |

The same `type` can be used more than once: give each an `id:` and refer to
its panels as `<id>.<panel>`, or just `<id>` for its main panel.

### Gmail

1. Turn on [2-Step Verification](https://myaccount.google.com/signinoptions/two-step-verification)
   for your Google account, if it isn't already.
2. Create an app password at
   [myaccount.google.com/apppasswords](https://myaccount.google.com/apppasswords)
   (name it "Glance"). Google shows 16 letters once.
3. Add the integration and put it in the layout:

```yaml
layout:
  side: [mail, calendar.tomorrow]   # in place of to-dos; or just the count:
  # header: [mail.count, weather.now]
integrations:
  - type: mail
    address: you@gmail.com
    password: abcd efgh ijkl mnop     # the app password (or ${GMAIL_APP_PASSWORD})
    # search: "is:unread is:important"  # any Gmail search; default: unread in Primary
    # subjects: false                   # show only who it's from, not what about
    # show: 5
```

It checks every 5 minutes and opens the mailbox read-only. The password is
stored in the config on the device, so keep `token:` set if other machines can
reach it. Subjects end up on a screen in your home: `subjects: false` keeps
them private. Other providers work the same way with their own `server:`
(e.g. `imap.fastmail.com`, `imap.mail.me.com` for iCloud,
`outlook.office365.com`), using an app password where they require one;
`search:` is Gmail-only, elsewhere it counts unread mail.

### iOS Reminders

Apple has no API for Reminders, and since iOS 13 they no longer sync over
CalDAV. So instead of the dashboard fetching them, your iPhone **sends** them:
a Shortcut collects your open reminders and posts them to the dashboard over
your home Wi-Fi. The last batch is saved on the dashboard, so it survives
restarts.

**1. Add the integration** on the Settings page, and give it a place in the
layout. In portrait it reads best with the side column to itself:

```yaml
layout:
  side: [reminders.list]
integrations:
  - type: reminders
    days_ahead: 0      # overdue + today; raise to also show the next N days
    # lists: [Personal, Groceries]   # only these lists (default: all)
    # include_undated: false         # hide reminders without a due date
    # scroll: false                  # show what fits + "+N more" instead of scrolling
```

Save. Back on Settings, the **Status** table now shows a **Push URL** for
`reminders`, like `http://192.168.1.23:8080/api/push/reminders?token=…`.
Copy it. It needs `token:` in the config and `listen: 0.0.0.0:8080`; the app
sets both on first run.

**2. Make the Shortcut** on your iPhone (Shortcuts app → **+**), named e.g.
*Send Reminders to Dashboard*:

1. **Find Reminders**: tap *Add Filter* and choose *Is Completed* is *false*.
   Set *Sort by* to *Due Date*, and turn *Limit* off.
2. **Repeat with Each** item in *Reminders*.
3. Inside the repeat, a **Text** action containing the following, typing the
   `|` characters between the variables:
   `Repeat Item › Title` `|` `Repeat Item › Due Date` `|` `Repeat Item › List` `|` `Repeat Item › Is Flagged`.
   Tap the *Due Date* variable and set **Date Format: ISO 8601**, with
   *Include ISO 8601 Time* on.
4. After *End Repeat*: **Combine Text** *Repeat Results* with *New Lines*.
5. **Get Contents of URL**: paste the Push URL. Tap *Show More*, set
   **Method: POST**, **Request Body: File**, and choose *Combined Text* as
   the file.

Run it once with ▶. If it shows `ok: reminders updated`, your reminders are
on the dashboard. If it shows a `rejected:` message, the reason is in it.

**3. Run it automatically** (Shortcuts → **Automation** → **+**). For each
automation, choose **Run Immediately** and turn off *Notify When Run*:

- **App** → *Reminders* → *Is Closed*: syncs right after you edit a reminder.
- **Time of Day**, e.g. 7:00 and 12:00: catches reminders that became due.
- Optional: **Wi-Fi** → your home network: syncs when you get home.

The phone must be on the same network as the dashboard for a sync to work.
Away from home it simply fails, and the next sync at home catches up. Reserve
the Boox's IP address in your router so the Push URL keeps working. If the
phone hasn't synced for a day, the dashboard footer says so.

The list **scrolls**: swipe up and down on it. A "↓ 12 more" line shows how
many are below. The position is kept when the screen redraws, and goes back
to the top after 3 minutes untouched, so the display returns to what's due.

#### Ticking reminders off on the dashboard

Tap a reminder on the dashboard to tick it off. It's struck through straight
away, and the panel header shows "· 1 to sync". Tap it again to undo. The
next time the Shortcut runs, it completes those reminders on your iPhone
before sending the open ones. To set that up, add these actions to the
**very top** of the Shortcut, before *Find Reminders*:

1. **Get Contents of URL**: the same **Push URL**, left as **GET**. This
   downloads the titles you ticked, one per line.
2. **Split Text**: *Contents of URL*, by **New Lines**.
3. **Repeat with Each** item in *Split Text*, and inside it:
   1. **Find Reminders** where **Title** *is* **Repeat Item**, and
      **Is Not Completed**. Turn **Limit** on and set it to **1**.
   2. **If** *Reminders* **has any value**:
      - **Edit Reminder**: set **Is Completed** of *Reminders* to **on**.
   3. **End If**.
4. **End Repeat**.

The *If* matters: without it, a reminder the phone can't find (for example
one you renamed) would stop the Shortcut before it sends anything.

Things to know:

- **It isn't instant.** Ticks reach your iPhone the next time the Shortcut
  runs (when you leave Reminders, at the times you scheduled, or when you
  get home). The dashboard can't wake your phone.
- **Reminders are matched by title.** If two open reminders have exactly the
  same title, one of them is completed, and it may not be the one you meant.
- A tick that never gets completed (for example, after renaming the
  reminder on the phone) is dropped after a week. If one is still waiting
  after a day, the footer says so.

The same mechanism works for anything else that can make an HTTP request;
see [docs/integrations.md](docs/integrations.md).

### The pig

Add `companion: pig` to the `calendar` integration, and a little pixel-art
pig lives on the day bar, standing at the current time:

| When | The pig |
|---|---|
| Free time | trots along, a step each minute |
| In a meeting | sits with a "…" speech bubble |
| Done for the day | bounces with a heart |
| Night (before `wakes`, from `sleeps`) | curls up asleep with drifting z's, at the end of the bar |

```yaml
  - type: calendar
    companion: pig
    # or: companion: {animal: pig, wakes: "07:00", sleeps: "22:00"}
```

It's made for e-ink: it changes pose once a minute, at the same moment the
clock updates, so it adds no extra screen refreshes. On colour screens, which
redraw for free, it trots properly (and breathes while it sits or sleeps),
unless the device asks for reduced motion. To hide it at certain
times, use a view: `hide: {calendar: [pig]}`.

### Views: weekday and weekend

A view is a named variant of the dashboard that switches on by day and time.
For example, a weekend view that hides your work calendar:

```yaml
views:
  - name: Weekend
    when:
      - days: [fri]          # from Friday 18:00…
        from: "18:00"
      - days: [sat, sun]     # …through the weekend
    hide:
      calendar: [Work]       # calendar feed names (the `name:` of each feed)
      reminders: [Work]      # reminder list names
    # layout:                # optional: only the regions you list change
    #   side: [reminders.list, calendar.tomorrow, weather.tomorrow]
```

- **When:** `days` takes `mon`…`sun`, `weekdays` or `weekend`. The optional
  `from` and `to` ("HH:MM") limit it to part of the day, and `to` can be
  earlier than `from` to run past midnight. The first matching view wins;
  outside every view you get the normal dashboard.
- **Only:** the opposite of hide: per integration id, the *only* names to
  show. For example, just your shopping list at the weekend:
  `only: {reminders: [Groceries]}`. New lists you create later stay hidden
  too. It works for calendar feeds as well (`only: {calendar: [Personal]}`),
  and doesn't hide the pig; use `hide: {calendar: [pig]}` for that.
- **Hide:** per integration id, the names to hide. Hidden events also drop
  out of now/next, the day bar, the "booked" summary and tomorrow's preview.
  On Sunday evening, then, tomorrow's preview won't show Monday's work
  meetings.
- **Layout:** swap any regions. Regions you don't list keep the normal layout.

The screen switches by itself at the boundary (e.g. 18:00 on Friday). The
footer shows the active view's name, and Settings shows which view is active.
You can have as many views as you like, such as an evening view or a holiday
view.

### Security

The config holds secrets: calendar links are effectively passwords.

- Requests from the device itself are always allowed.
- If `token:` is set, other machines need `?token=…` once; after that a
  cookie is used. The app generates a token on first run.
- Pushes (`POST /api/push/<id>`) from other machines always need the token.
- Without a token, other machines can see the dashboard but never the
  settings page.
- The settings form rejects cross-site submissions. URLs are never written
  to logs, and fetch errors have URLs stripped.

## Adding things without code

Settings → **Recipes** has ready-made additions: Bitcoin and exchange rates,
a stock price, quote of the day, news and Hacker News headlines, YouTube and
GitHub releases, a Home Assistant sensor, steps from your phone, a household
message board, and more. Tap **Add**, check the snippet it puts into your
config, and Save.

Or write your own in a few lines. Any JSON API:

```yaml
- type: http
  id: bitcoin
  url: https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=usd
  title: Bitcoin
  value: bitcoin.usd        # the path to the number in the API's answer
  prefix: "$"
```

Then add `bitcoin` to a region in `layout:`. Any panel, built-in ones
included, can also get its own look with a `templates:` and `css:` block.

**[docs/no-code.md](docs/no-code.md)** covers `http`, `rss`, `push`, custom
templates and CSS, and how to share a recipe.

## Script plugins

For things that need logic, such as combining two APIs, calculating, or
filtering, write a short script. Its last line is what's shown:

```yaml
- type: script
  id: bins
  title: Bins
  options: { day: Tuesday, first: 2026-11-03, bins: [Recycling, General waste] }
  code: |
    let weeks = (-days_until(options.first)) / 7;
    options.bins[weeks % options.bins.len()] + " this week"
```

**Settings → Plugins** lets you write, test-run and save scripts on the
tablet itself. Scripts are sandboxed: they can fetch web addresses, but can't
touch files or the device, and are stopped if they run too long. See
**[docs/plugins.md](docs/plugins.md)**.

## Adding an integration in Rust

For what scripts can't do (OAuth, tap actions, pushing data back), see
**[docs/integrations.md](docs/integrations.md)**. In short:

1. Write `src/integrations/<name>.rs`: a config struct, a `fetch()` that
   returns your data, and a `panels()` that turns data into panels.
2. Add `templates/panels/<name>/<panel>.html`.
3. Add one line to `src/integrations/mod.rs`.

The framework handles scheduling, retries, keeping the last good data,
"offline" warnings, demo mode, the settings page, and redrawing the e-ink
screen only when something changes. The guide includes a recipe for a stock
ticker. [`bluesky.rs`](src/integrations/bluesky.rs) is a complete,
commented example that calls a real API.

## How it works

```
src/core/            framework
  source.rs          the Source trait integrations implement; caching and failure handling
  app.rs             builds integrations from config, refresh loops, page assembly, hot reload
  server.rs          routes, access control, settings page
  config.rs, http.rs, time.rs, logs.rs, starter.rs
src/integrations/    calendar/, weather.rs, tasks.rs, bluesky.rs, mod.rs (registry)
src/android.rs       JNI entry point used by the app
templates/           page.html (shell + client JS), settings.html, macros.html (icons),
                     panels/<integration>/*.html + style.css
android/             the Android app (Java): fullscreen WebView + boot receiver
```

The page is built for e-ink:

- **It redraws only when something changes.** The page checks
  `/api/version` every `poll_seconds`. The version is a hash of all panel
  data, so it changes only when your data does. Panels can also schedule a
  redraw, for example when a meeting ends. The clock and countdowns tick in
  place, client-side.
- It uses the server's clock, so a drifting tablet clock doesn't matter.
- If a source can't be fetched, the last good data stays on screen and a
  small note appears in the footer.
- The JavaScript is ES5 and the CSS is conservative (grid and custom
  properties, Chrome 57 / Safari 10.1 or newer), so old tablet browsers can run
  it. The app says so if the device's WebView is too old.
- Colours come from CSS variables (`--ink`, `--paper`, `--accent`…), with one
  set per screen type and theme, so panels never hard-code a colour and every
  panel works on every screen.
- HTTPS uses rustls with bundled root certificates, so it doesn't depend on
  the tablet's 2019-era system certificate store.

## Building

```sh
cargo test                      # unit tests, plus full-page renders of every panel
cargo clippy --all-targets
android/hosttest/run.sh         # calls the app's JNI entry point from a desktop JVM
```

The APK needs the Android SDK and NDK, plus:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk
cd android && ANDROID_NDK_HOME=/path/to/ndk ./gradlew assembleRelease
# → android/app/build/outputs/apk/release/app-release.apk
```

Gradle cross-compiles the Rust library first.

**Publishing a release:** bump the version in `Cargo.toml` and
`android/app/build.gradle` (`versionName`, and `versionCode` by one), merge,
then push a tag: `git tag v0.11.0 && git push origin v0.11.0`. The *Release*
workflow tests, builds the APK and publishes it with a checksum. Add the
signing secrets described at the top of
[`release.yml`](.github/workflows/release.yml) first, so each release installs
as an update over the last; without them every release needs a reinstall.
 CI (`.github/workflows/ci.yml`)
runs the tests on every push. The APK job only runs when you start the
workflow by hand (Actions → CI → Run workflow), and keeps the APK for 7 days.

`docs/screenshot.js` renders the page at the Note 3's 1404×1872 resolution.
Add `?screen=color` (or `color-eink`, `&theme=dark`) to the served page's
address to preview the other looks.
