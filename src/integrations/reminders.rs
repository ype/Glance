//! Apple Reminders, pushed from an iPhone by a Shortcut.
//!
//! Apple offers no API for Reminders (and since iOS 13 they no longer sync
//! over CalDAV), so the phone sends them: a Shortcut finds open reminders and
//! POSTs them to `/api/push/<id>?token=…`. See "iOS Reminders" in the README.
//!
//! Accepted bodies:
//! - Text, one reminder per line: `title|due|list|flagged` (`|` is easy to
//!   type on an iPhone; tabs also work). Only the title is required.
//! - JSON: `[{"title", "due", "list", "flagged", "completed"}, …]`, or the
//!   same array under a `"reminders"` key.
//!
//! Ticking off on the dashboard: tapping a reminder adds its title to a
//! pending list (saved to disk). The Shortcut fetches it with
//! `GET /api/push/<id>` and completes those reminders on the phone; the next
//! push no longer contains them, which clears them here.
//!
//! Panel: `list`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::{NaiveDate, NaiveDateTime, Utc};

use crate::core::source::InstanceCtx;

use crate::core::prelude::*;

const MAX_ITEMS: usize = 1000;
/// Ticked reminders the phone never completed (e.g. renamed) are dropped after this.
const PENDING_DAYS: i64 = 7;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemindersConfig {
    #[serde(default = "default_title")]
    pub title: String,
    /// Only show these lists (case-insensitive). Default: all lists.
    #[serde(default)]
    pub lists: Vec<String>,
    /// Also show reminders due in the next N days (overdue and today's are
    /// always shown).
    #[serde(default)]
    pub days_ahead: u32,
    /// Show reminders without a due date.
    #[serde(default = "yes")]
    pub include_undated: bool,
    /// Show each reminder's list name.
    #[serde(default)]
    pub show_lists: bool,
    /// Scroll through all reminders (true), or show what fits plus "+N more".
    #[serde(default = "yes")]
    pub scroll: bool,
    /// Warn in the footer when the phone hasn't synced for this long.
    #[serde(default = "default_stale")]
    pub stale_hours: u64,
}

fn default_title() -> String {
    "Reminders".into()
}
fn yes() -> bool {
    true
}
fn default_stale() -> u64 {
    24
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub title: String,
    pub due: Option<DateTime<Tz>>,
    /// Due on a day, without a time.
    pub all_day: bool,
    pub list: String,
    pub flagged: bool,
}

#[derive(Debug, Clone)]
pub struct RemindersData {
    pub items: Vec<Item>,
    pub received: DateTime<Utc>,
    /// Due dates that couldn't be understood (shown as undated).
    pub bad_dates: usize,
}

pub struct Reminders {
    cfg: RemindersConfig,
    tz: Tz,
    clock_24h: bool,
    /// Titles ticked on the dashboard, waiting for the phone → when ticked (epoch).
    pending: Mutex<BTreeMap<String, i64>>,
    pending_file: Option<PathBuf>,
}

impl Reminders {
    fn pending(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, i64>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save_pending(&self, pending: &BTreeMap<String, i64>) {
        let Some(path) = &self.pending_file else {
            return;
        };
        let text: String = pending
            .iter()
            .map(|(t, at)| format!("{at}\t{t}\n"))
            .collect();
        let res = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")))?;
            let tmp = path.with_extension("pending.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, path)
        })();
        if let Err(e) = res {
            tracing::warn!("couldn't save ticked reminders: {e}");
        }
    }
}

#[derive(Serialize)]
struct Row {
    title: String,
    /// "14:30", "Tomorrow", "Fri", "Yesterday", "24 Nov", or "". For overdue
    /// reminders this is when they were due.
    when: String,
    /// overdue | today | later | undated | done (ticked here, not yet synced)
    state: &'static str,
    list: String,
    flagged: bool,
}

#[derive(Serialize)]
struct ListPanel<'a> {
    title: &'a str,
    rows: Vec<Row>,
    /// Ticked here, waiting for the phone.
    waiting: usize,
}

impl Source for Reminders {
    const KIND: &'static str = "reminders";
    const DESCRIPTION: &'static str =
        "Apple Reminders, sent from your iPhone by a Shortcut (see the README). Panel: list.";
    const EXAMPLE: &'static str = "- type: reminders\n  days_ahead: 0          # also show the next N days\n  # lists: [Personal, Groceries]\n  # scroll: false        # show what fits + \"+N more\" instead of scrolling";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[(
        "reminders/list.html",
        include_str!("../../templates/panels/reminders/list.html"),
    )];
    const CSS: &'static str = include_str!("../../templates/panels/reminders/style.css");
    const PULLS: bool = false;
    const ACCEPTS_PUSH: bool = true;

    type Config = RemindersConfig;
    type Data = RemindersData;

    fn new(cfg: RemindersConfig, core: &Config) -> anyhow::Result<Self> {
        Ok(Self {
            cfg,
            tz: core.tz()?,
            clock_24h: core.clock_24h,
            pending: Mutex::new(BTreeMap::new()),
            pending_file: None,
        })
    }

    fn attach(&mut self, ctx: &InstanceCtx) {
        let path = ctx.file("pending");
        if let Ok(text) = std::fs::read_to_string(&path) {
            let loaded = text.lines().filter_map(|l| {
                let (at, title) = l.split_once('\t')?;
                Some((title.to_string(), at.parse().ok()?))
            });
            self.pending().extend(loaded);
        }
        self.pending_file = Some(path);
    }

    fn action(&self, name: &str, arg: &str) -> anyhow::Result<()> {
        anyhow::ensure!(name == "toggle", "unknown action {name:?}");
        let title = clean(arg);
        anyhow::ensure!(
            !title.is_empty() && title.len() <= 1000,
            "missing reminder title"
        );
        let mut p = self.pending();
        if p.remove(&title).is_none() {
            p.insert(title, Utc::now().timestamp());
        }
        self.save_pending(&p);
        Ok(())
    }

    /// Titles to complete on the phone, one per line.
    fn outbox(&self) -> Option<String> {
        Some(self.pending().keys().map(|t| format!("{t}\n")).collect())
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(3600) // unused: data is pushed
    }

    async fn fetch(&self, _ctx: &FetchCtx) -> anyhow::Result<RemindersData> {
        anyhow::bail!("reminders are pushed from your phone, not fetched")
    }

    fn parse_push(&self, body: &[u8], received: DateTime<Utc>) -> anyhow::Result<RemindersData> {
        let text =
            std::str::from_utf8(body).map_err(|_| anyhow::anyhow!("body is not UTF-8 text"))?;
        let (items, bad_dates) = parse(text, &self.tz)?;
        // Ticked reminders that the phone no longer lists as open have been
        // completed there: stop waiting for them. Give up after a week.
        let cutoff = (received - ChronoDuration::days(PENDING_DAYS)).timestamp();
        let mut p = self.pending();
        let before = p.len();
        p.retain(|title, at| *at > cutoff && items.iter().any(|i| &i.title == title));
        if p.len() != before {
            self.save_pending(&p);
        }
        drop(p);
        Ok(RemindersData {
            items,
            received,
            bad_dates,
        })
    }

    fn demo(&self, now: DateTime<Tz>) -> Option<RemindersData> {
        let today = day_start(now);
        let at = |d: i64, h: i64, m: i64| {
            today + ChronoDuration::days(d) + ChronoDuration::hours(h) + ChronoDuration::minutes(m)
        };
        let item = |title: &str, due: Option<DateTime<Tz>>, all_day, flagged| Item {
            title: title.into(),
            due,
            all_day,
            list: "Personal".into(),
            flagged,
        };
        Some(RemindersData {
            items: vec![
                item("Return library books", Some(at(-1, 0, 0)), true, false),
                item("Call the dentist back", Some(at(0, 9, 0)), false, true),
                item("Pick up prescription", Some(at(0, 17, 30)), false, false),
                item("Water the plants", Some(at(0, 0, 0)), true, false),
                item("Buy a birthday card", None, false, false),
                item("Book MOT", Some(at(3, 0, 0)), true, false),
            ],
            received: (today + ChronoDuration::hours(now.hour() as i64)).with_timezone(&Utc),
            bad_dates: 0,
        })
    }

    fn panels(&self, data: &RemindersData, ctx: &RenderCtx) -> Vec<Panel> {
        let now = ctx.now;
        let today = ctx.today();
        let tomorrow = next_day(now);
        let mut horizon = tomorrow;
        for _ in 0..self.cfg.days_ahead {
            horizon = next_day(horizon);
        }
        let lists: Vec<String> = self.cfg.lists.iter().map(|l| l.to_lowercase()).collect();

        let pending = self.pending();
        let mut waiting = 0;
        let mut next_change: Option<DateTime<Tz>> = None;
        let mut rows: Vec<(u8, bool, Option<DateTime<Tz>>, Row)> = Vec::new();
        for it in &data.items {
            if !lists.is_empty() && !lists.contains(&it.list.to_lowercase()) {
                continue;
            }
            if ctx.is_hidden(&it.list) {
                continue; // hidden by the active view, e.g. a Work list at weekends
            }
            if pending.contains_key(&it.title) {
                // Ticked here: shown struck through at the end until the phone syncs.
                waiting += 1;
                let row = Row {
                    title: it.title.clone(),
                    when: String::new(),
                    state: "done",
                    list: String::new(),
                    flagged: false,
                };
                rows.push((4, true, it.due, row));
                continue;
            }
            let (state, rank, when) = match it.due {
                None if self.cfg.include_undated => ("undated", 3, String::new()),
                None => continue,
                Some(d) if it.all_day => {
                    let day = day_start(d.with_timezone(&ctx.tz()));
                    if day < today {
                        ("overdue", 0, past_label(day, today))
                    } else if day < tomorrow {
                        ("today", 1, String::new())
                    } else if day < horizon {
                        ("later", 2, day_label(day, tomorrow))
                    } else {
                        continue;
                    }
                }
                Some(d) => {
                    let d = d.with_timezone(&ctx.tz());
                    if d <= now {
                        let label = if d >= today {
                            ctx.time(d)
                        } else {
                            past_label(day_start(d), today)
                        };
                        ("overdue", 0, label)
                    } else if d < tomorrow {
                        next_change = Some(next_change.map_or(d, |n| n.min(d))); // becomes overdue
                        ("today", 1, ctx.time(d))
                    } else if d < horizon {
                        (
                            "later",
                            2,
                            format!("{} {}", day_label(day_start(d), tomorrow), ctx.time(d)),
                        )
                    } else {
                        continue;
                    }
                }
            };
            let row = Row {
                title: it.title.clone(),
                when,
                state,
                list: if self.cfg.show_lists {
                    it.list.clone()
                } else {
                    String::new()
                },
                flagged: it.flagged,
            };
            rows.push((rank, !it.flagged, it.due, row));
        }
        // Overdue, then today, later, undated; flagged first; then by due time.
        rows.sort_by_key(|r| (r.0, r.1, r.2));

        vec![
            Panel::new(
                "list",
                "reminders/list.html",
                ListPanel {
                    title: &self.cfg.title,
                    rows: rows.into_iter().map(|r| r.3).collect(),
                    waiting,
                },
            )
            .changes_at(next_change)
            .grow(),
        ]
        .into_iter()
        .map(|p| if self.cfg.scroll { p.scroll() } else { p })
        .collect()
    }

    fn warnings(&self, data: &RemindersData) -> Vec<String> {
        let mut w = Vec::new();
        let age = Utc::now() - data.received;
        if age > ChronoDuration::hours(self.cfg.stale_hours as i64) {
            let t = data.received.with_timezone(&self.tz);
            let time = crate::core::time::fmt_time(t, self.clock_24h);
            w.push(format!(
                "Reminders last synced {} {time}",
                t.format("%a %-d %b")
            ));
        }
        let stale = (Utc::now() - ChronoDuration::hours(self.cfg.stale_hours as i64)).timestamp();
        let old = self.pending().values().filter(|at| **at < stale).count();
        if old > 0 {
            w.push(format!(
                "{old} ticked reminder(s) not yet completed on your iPhone"
            ));
        }
        if data.bad_dates > 0 {
            w.push(format!(
                "{} reminder due date(s) not understood",
                data.bad_dates
            ));
        }
        w
    }
}

/// When an overdue reminder was due: "Yesterday", "Mon" (this week), or "24 Nov".
fn past_label(day: DateTime<Tz>, today: DateTime<Tz>) -> String {
    let days = (today.date_naive() - day.date_naive()).num_days();
    match days {
        1 => "Yesterday".into(),
        2..=6 => day.format("%a").to_string(),
        _ => day.format("%-d %b").to_string(),
    }
}

fn day_label(day: DateTime<Tz>, tomorrow: DateTime<Tz>) -> String {
    if day_start(day) == tomorrow {
        "Tomorrow".into()
    } else {
        day.format("%a").to_string()
    }
}

// ---------------------------------------------------------------------------
// Parsing

/// Returns the open reminders and how many due dates weren't understood.
pub fn parse(text: &str, tz: &Tz) -> anyhow::Result<(Vec<Item>, usize)> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let mut bad = 0;
    let mut items = Vec::new();
    if t.starts_with('[') || t.starts_with('{') {
        let v: serde_json::Value =
            serde_json::from_str(t).map_err(|e| anyhow::anyhow!("invalid JSON: {e}"))?;
        let arr = match &v {
            serde_json::Value::Array(a) => a,
            serde_json::Value::Object(o) => o
                .get("reminders")
                .and_then(|r| r.as_array())
                .ok_or_else(|| {
                    anyhow::anyhow!("expected a list, or an object with a \"reminders\" list")
                })?,
            _ => unreachable!(),
        };
        for r in arr {
            let field = |keys: &[&str]| keys.iter().find_map(|k| r.get(*k)).cloned();
            let s = |keys: &[&str]| field(keys).map(|v| as_text(&v)).unwrap_or_default();
            if field(&["completed", "isCompleted", "is_completed"])
                .is_some_and(|v| truthy(&as_text(&v)))
            {
                continue;
            }
            let title = s(&["title", "name", "text"]);
            if title.trim().is_empty() {
                continue;
            }
            let (due, all_day, ok) = parse_due(&s(&["due", "dueDate", "due_date"]), tz);
            bad += usize::from(!ok);
            items.push(Item {
                title: clean(&title),
                due,
                all_day,
                list: clean(&s(&["list", "listName", "list_name"])),
                flagged: truthy(&s(&["flagged", "isFlagged", "is_flagged"])),
            });
        }
    } else {
        for line in t.lines() {
            // Tabs if the line has any (titles may then contain "|"), else "|".
            let sep = if line.contains('\t') { '\t' } else { '|' };
            let mut f = line.split(sep);
            let title = f.next().unwrap_or("").trim();
            if title.is_empty() {
                continue;
            }
            let (due, all_day, ok) = parse_due(f.next().unwrap_or(""), tz);
            bad += usize::from(!ok);
            items.push(Item {
                title: clean(title),
                due,
                all_day,
                list: clean(f.next().unwrap_or("")),
                flagged: truthy(f.next().unwrap_or("")),
            });
        }
    }
    anyhow::ensure!(
        items.len() <= MAX_ITEMS,
        "too many reminders ({}; max {MAX_ITEMS})",
        items.len()
    );
    Ok((items, bad))
}

fn as_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn truthy(s: &str) -> bool {
    matches!(
        s.trim().to_lowercase().as_str(),
        "1" | "true" | "yes" | "y" | "flagged"
    )
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses the many shapes a Shortcuts date can take. Returns
/// `(due, all_day, understood)`; an empty string is "no due date" and fine.
fn parse_due(s: &str, tz: &Tz) -> (Option<DateTime<Tz>>, bool, bool) {
    let s = s.trim();
    if s.is_empty() {
        return (None, false, true);
    }
    // A reminder due "on a day" arrives as midnight local time.
    let midnight = |d: &DateTime<Tz>| d.hour() == 0 && d.minute() == 0;
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S %z",
        "%Y-%m-%dT%H:%M%:z",
    ] {
        if let Ok(d) = DateTime::parse_from_str(s, fmt) {
            let d = d.with_timezone(tz);
            return (Some(d), midnight(&d), true);
        }
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        let d = d.with_timezone(tz);
        return (Some(d), midnight(&d), true);
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, fmt) {
            let d = localize(tz, n);
            return (Some(d), midnight(&d), true);
        }
    }
    if let Ok(n) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return (
            Some(localize(tz, n.and_hms_opt(0, 0, 0).unwrap())),
            true,
            true,
        );
    }
    (None, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Units;
    use chrono::TimeZone;

    const TZ: Tz = chrono_tz::Europe::London;

    /// (title, when, state) of a rendered row.
    type Shown = (String, String, String);

    fn at(d: u32, h: u32, m: u32) -> DateTime<Tz> {
        TZ.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap()
    }

    fn source(cfg: &str) -> Reminders {
        let core = crate::core::config::Config::parse(
            "timezone: Europe/London",
            std::path::Path::new("."),
        )
        .unwrap();
        Reminders::new(serde_yaml::from_str(cfg).unwrap(), &core).unwrap()
    }

    fn rows(src: &Reminders, body: &str, now: DateTime<Tz>) -> (Vec<Shown>, Option<DateTime<Tz>>) {
        let data = src.parse_push(body.as_bytes(), Utc::now()).unwrap();
        let ctx = RenderCtx {
            now,
            clock_24h: true,
            units: Units::Metric,
            hide: vec![],
            only: vec![],
        };
        let p = src.panels(&data, &ctx).remove(0);
        let r = p.data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["title"].as_str().unwrap().to_string(),
                    r["when"].as_str().unwrap().to_string(),
                    r["state"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        (r, p.next_change)
    }

    #[test]
    fn text_format_from_a_shortcut() {
        // As a Shortcut produces it: ISO dates with offsets, some empty fields.
        let body = "Buy milk\t2026-11-26T17:30:00+00:00\tGroceries\tNo\n\
                    Call dentist\t2026-11-26T09:00:00Z\tPersonal\tYes\n\
                    Return books\t2026-11-25\tPersonal\t\n\
                    Birthday card\t\tPersonal\n\
                    Future thing\t2026-11-30T10:00:00+00:00\tPersonal\n\
                    \n\
                    Water plants\t2026-11-26T00:00:00+00:00\n";
        let src = source("{}");
        let (r, next) = rows(&src, body, at(26, 10, 0));
        let got: Vec<_> = r.iter().map(|(t, w, s)| format!("{t}|{w}|{s}")).collect();
        assert_eq!(
            got,
            [
                "Call dentist|09:00|overdue", // 09:00 has passed; flagged first
                "Return books|Yesterday|overdue",
                "Water plants||today", // midnight = due "on the day"
                "Buy milk|17:30|today",
                "Birthday card||undated",
            ]
        );
        // Redraw when "Buy milk" becomes overdue.
        assert_eq!(next, Some(at(26, 17, 30)));
    }

    #[test]
    fn json_format_and_filters() {
        let body = r#"{"reminders": [
            {"title": "A", "due": "2026-11-27 09:00", "list": "Work", "flagged": "Yes"},
            {"title": "B", "dueDate": null, "list": "Personal"},
            {"name": "C", "due": "2026-11-26", "list": "Personal", "completed": true},
            {"title": "D", "due": "2026-11-26T15:00:00+0000", "listName": "personal", "isFlagged": false}
        ]}"#;
        let src = source("{lists: [Personal], days_ahead: 1, include_undated: false}");
        let (r, _) = rows(&src, body, at(26, 10, 0));
        let got: Vec<_> = r.iter().map(|(t, w, s)| format!("{t}|{w}|{s}")).collect();
        assert_eq!(got, ["D|15:00|today"]);

        let src = source("{days_ahead: 1}");
        let (r, _) = rows(&src, body, at(26, 10, 0));
        let got: Vec<_> = r.iter().map(|(t, w, _)| format!("{t}|{w}")).collect();
        assert_eq!(got, ["D|15:00", "A|Tomorrow 09:00", "B|"]);
    }

    #[test]
    fn pipe_separated_lines() {
        // What the README's Shortcut sends: fields joined with "|".
        let body =
            "Call dentist|2026-11-26T09:00:00Z|Personal|Yes\nBuy milk||Groceries|No\nPlain title\n";
        let (items, bad) = parse(body, &TZ).unwrap();
        assert_eq!(bad, 0);
        assert_eq!(items.len(), 3);
        assert_eq!(
            (
                items[0].title.as_str(),
                items[0].flagged,
                items[0].list.as_str()
            ),
            ("Call dentist", true, "Personal")
        );
        assert_eq!(items[0].due, Some(at(26, 9, 0)));
        assert_eq!((items[1].due, items[1].flagged), (None, false));
        assert_eq!(items[2].title, "Plain title");
    }

    #[test]
    fn overdue_labels() {
        let src = source("{}");
        let body = "Week\t2026-11-23\nOld\t2026-11-02T10:00:00+00:00\n";
        let (r, _) = rows(&src, body, at(26, 10, 0));
        let got: Vec<_> = r.iter().map(|(t, w, _)| format!("{t}|{w}")).collect();
        assert_eq!(got, ["Old|2 Nov", "Week|Mon"]);
    }

    #[test]
    fn bad_dates_are_counted_not_fatal() {
        let (items, bad) = parse("Thing\t26 Nov 2026 at 9:00\n", &TZ).unwrap();
        assert_eq!((items.len(), bad, items[0].due), (1, 1, None));
        assert!(parse("[not json", &TZ).is_err());
        assert_eq!(parse("", &TZ).unwrap().0.len(), 0); // everything done
    }

    #[test]
    fn panel_data_is_stable_until_something_becomes_overdue() {
        let src = source("{}");
        let body = "X\t2026-11-26T12:00:00+00:00\n";
        let data = |h, m| {
            let d = src
                .parse_push(
                    body.as_bytes(),
                    Utc.with_ymd_and_hms(2026, 11, 26, 8, 0, 0).unwrap(),
                )
                .unwrap();
            let ctx = RenderCtx {
                now: at(26, h, m),
                clock_24h: true,
                units: Units::Metric,
                hide: vec![],
                only: vec![],
            };
            serde_json::to_string(&src.panels(&d, &ctx)[0].data).unwrap()
        };
        assert_eq!(data(10, 0), data(11, 59));
        assert_ne!(data(10, 0), data(12, 1));
    }

    #[test]
    fn ticking_off_on_the_dashboard() {
        let src = source("{}");
        let t0 = Utc.with_ymd_and_hms(2026, 11, 26, 8, 0, 0).unwrap();
        let body = "Buy milk||Groceries|No\nShoes||Personal|No\n";
        src.parse_push(body.as_bytes(), t0).unwrap();

        // Tap: struck through, moved to the end, counted, and offered to the phone.
        src.action("toggle", "Buy milk").unwrap();
        let (r, _) = rows(&src, body, at(26, 10, 0));
        assert_eq!(
            r.iter()
                .map(|(t, _, s)| format!("{t}|{s}"))
                .collect::<Vec<_>>(),
            ["Shoes|undated", "Buy milk|done"]
        );
        assert_eq!(src.outbox().unwrap(), "Buy milk\n");

        // Tap again: undone.
        src.action("toggle", "Buy milk").unwrap();
        assert_eq!(src.outbox().unwrap(), "");
        src.action("toggle", "Buy milk").unwrap();

        // Still open on the phone: keep waiting.
        src.parse_push(body.as_bytes(), t0 + ChronoDuration::hours(1))
            .unwrap();
        assert_eq!(src.outbox().unwrap(), "Buy milk\n");
        // Completed on the phone (no longer pushed): done waiting.
        src.parse_push(b"Shoes||Personal|No\n", t0 + ChronoDuration::hours(2))
            .unwrap();
        assert_eq!(src.outbox().unwrap(), "");

        assert!(src.action("delete", "Shoes").is_err());
        assert!(src.action("toggle", "  ").is_err());
    }

    #[test]
    fn ticks_the_phone_never_completes_expire_after_a_week() {
        let src = source("{}");
        let body = b"Renamed on phone? still here\n";
        src.action("toggle", "Renamed on phone? still here")
            .unwrap();
        src.parse_push(body, Utc::now() + ChronoDuration::days(3))
            .unwrap();
        assert_eq!(src.outbox().unwrap().lines().count(), 1);
        src.parse_push(body, Utc::now() + ChronoDuration::days(8))
            .unwrap();
        assert_eq!(src.outbox().unwrap(), "");
    }

    #[test]
    fn views_can_hide_lists() {
        let src = source("{}");
        let data = src
            .parse_push(b"Email Bob||Work|No\nShoes||Personal|No\n", Utc::now())
            .unwrap();
        let ctx = |hide: &[&str]| RenderCtx {
            now: at(26, 10, 0),
            clock_24h: true,
            units: Units::Metric,
            hide: hide.iter().map(|s| s.to_string()).collect(),
            only: vec![],
        };
        let titles = |c| {
            src.panels(&data, &c)[0].data["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["title"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(ctx(&[])), ["Email Bob", "Shoes"]);
        assert_eq!(titles(ctx(&["work"])), ["Shoes"]); // case-insensitive
    }

    #[test]
    fn scrolls_by_default() {
        let ctx = RenderCtx {
            now: at(26, 10, 0),
            clock_24h: true,
            units: Units::Metric,
            hide: vec![],
            only: vec![],
        };
        let data = |src: &Reminders| src.parse_push(b"A\nB\n", Utc::now()).unwrap();
        let on = source("{}");
        assert!(on.panels(&data(&on), &ctx)[0].scroll);
        let off = source("{scroll: false}");
        assert!(!off.panels(&data(&off), &ctx)[0].scroll);
    }

    #[test]
    fn identical_pushes_do_not_cause_a_redraw() {
        let src = source("{}");
        let ctx = RenderCtx {
            now: at(26, 10, 0),
            clock_24h: true,
            units: Units::Metric,
            hide: vec![],
            only: vec![],
        };
        let render = |received| {
            let d = src
                .parse_push(b"X\t2026-11-26T12:00:00+00:00\n", received)
                .unwrap();
            serde_json::to_string(&src.panels(&d, &ctx)[0].data).unwrap()
        };
        let t = Utc.with_ymd_and_hms(2026, 11, 26, 8, 0, 0).unwrap();
        assert_eq!(render(t), render(t + ChronoDuration::minutes(15)));
    }
}
