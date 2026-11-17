//! Turns raw data into exactly what the page shows. The template stays dumb.
//!
//! Everything time-relative that changes every minute (clock, "in 12 min")
//! is computed client-side from epoch timestamps, so the server-side view —
//! and therefore the version hash — only changes when the screen really
//! needs a redraw. That matters on e-ink: every reload is a visible flash.

use std::hash::{DefaultHasher, Hash, Hasher};

use chrono::{DateTime, Datelike, Duration, NaiveTime, Offset, Timelike};
use chrono_tz::Tz;
use serde::Serialize;

use crate::config::Config;
use crate::ical::{Event, localize};
use crate::tasks::Task;
use crate::weather::{Weather, describe};

const MAX_AGENDA_ROWS: usize = 12;
const MAX_TOMORROW_ROWS: usize = 3;

pub struct Inputs<'a> {
    pub now: DateTime<Tz>,
    pub config: &'a Config,
    pub events: &'a [Event],
    pub weather: Option<&'a Weather>,
    pub tasks: Option<&'a [Task]>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct View {
    pub version: String,
    /// Server time when rendered (client keeps the clock ticking from here).
    pub now_epoch: i64,
    pub time_str: String,
    pub next_change_epoch: i64,
    pub poll_seconds: u64,
    pub clock_24h: bool,
    /// Current UTC offset of the dashboard timezone, for the client-side clock.
    pub utc_offset: i32,

    pub weekday: String,
    pub date: String,
    pub location: String,
    pub summary: String,
    pub focus: Focus,
    pub all_day: Vec<Row>,
    pub agenda: Vec<Row>,
    pub agenda_hidden_past: usize,
    pub agenda_hidden_later: usize,
    pub daybar: DayBar,
    pub weather: Option<WeatherView>,
    pub tomorrow: Tomorrow,
    pub tasks: Option<Vec<Task>>,
    pub tasks_more: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Row {
    pub title: String,
    pub time: String,
    pub start_str: String,
    pub end_str: String,
    pub start_epoch: i64,
    pub end_epoch: i64,
    /// past | now | next | later
    pub state: &'static str,
    pub location: String,
    pub calendar: String,
    pub duration: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Focus {
    pub now: Vec<Row>,
    pub next: Option<Row>,
    /// Shown when nothing is on right now.
    pub idle_text: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DayBar {
    pub start_epoch: i64,
    pub end_epoch: i64,
    pub ticks: Vec<Tick>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tick {
    pub pct: f64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Block {
    pub left: f64,
    pub width: f64,
    pub past: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WeatherView {
    pub temp: String,
    pub label: String,
    pub icon: &'static str,
    pub feels: String,
    pub hi: String,
    pub lo: String,
    pub precip: String,
    pub wind: String,
    pub sunrise: String,
    pub sunset: String,
    pub hours: Vec<HourView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HourView {
    pub label: String,
    pub icon: &'static str,
    pub temp: String,
    pub precip: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Tomorrow {
    pub weekday: String,
    pub all_day: Vec<String>,
    pub events: Vec<Row>,
    pub more: usize,
    pub weather: String,
    pub weather_icon: &'static str,
}

// ---------------------------------------------------------------------------

pub fn fmt_time(t: DateTime<Tz>, h24: bool) -> String {
    if h24 {
        t.format("%H:%M").to_string()
    } else {
        let (pm, h) = t.hour12();
        let ampm = if pm { "pm" } else { "am" };
        if t.minute() == 0 {
            format!("{h}{ampm}")
        } else {
            format!("{h}:{:02}{ampm}", t.minute())
        }
    }
}

pub fn fmt_duration(d: Duration) -> String {
    let m = d.num_minutes().max(0);
    match (m / 60, m % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

fn day_start(t: DateTime<Tz>) -> DateTime<Tz> {
    localize(&t.timezone(), t.date_naive().and_time(NaiveTime::MIN))
}

fn temp(v: f64) -> String {
    format!("{}°", v.round() as i64)
}

/// Merges overlapping intervals.
fn union(mut iv: Vec<(DateTime<Tz>, DateTime<Tz>)>) -> Vec<(DateTime<Tz>, DateTime<Tz>)> {
    iv.sort();
    let mut out: Vec<(DateTime<Tz>, DateTime<Tz>)> = Vec::new();
    for (s, e) in iv {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

fn row(e: &Event, h24: bool, state: &'static str) -> Row {
    let time = if e.all_day {
        String::new()
    } else if e.start == e.end {
        fmt_time(e.start, h24)
    } else {
        format!("{}–{}", fmt_time(e.start, h24), fmt_time(e.end, h24))
    };
    Row {
        title: e.title.clone(),
        time,
        start_str: if e.all_day {
            String::new()
        } else {
            fmt_time(e.start, h24)
        },
        end_str: if e.all_day {
            String::new()
        } else {
            fmt_time(e.end, h24)
        },
        start_epoch: e.start.timestamp(),
        end_epoch: e.end.timestamp(),
        state,
        location: e.location.clone(),
        calendar: e.calendar.clone(),
        duration: if e.all_day {
            String::new()
        } else {
            fmt_duration(e.end - e.start)
        },
    }
}

pub fn build(inp: Inputs) -> View {
    let now = inp.now;
    let cfg = inp.config;
    let h24 = cfg.clock_24h;
    let today = day_start(now);
    let tomorrow = day_start(today + Duration::hours(36));
    let day_after = day_start(tomorrow + Duration::hours(36));

    let todays: Vec<&Event> = inp
        .events
        .iter()
        .filter(|e| e.overlaps(today, tomorrow))
        .collect();
    let all_day_today: Vec<&Event> = todays.iter().copied().filter(|e| e.all_day).collect();
    let mut timed: Vec<&Event> = todays.iter().copied().filter(|e| !e.all_day).collect();
    timed.sort_by_key(|e| (e.start, e.end));

    // --- now / next ---------------------------------------------------------
    let is_now = |e: &Event| e.start <= now && now < e.end;
    let upcoming_all: Vec<&Event> = {
        let mut v: Vec<&Event> = inp
            .events
            .iter()
            .filter(|e| !e.all_day && e.start > now && e.start < day_after)
            .collect();
        v.sort_by_key(|e| e.start);
        v
    };
    let next_ev = upcoming_all.first().copied();
    let next_today = next_ev.filter(|e| e.start < tomorrow);

    let agenda_rows: Vec<Row> = timed
        .iter()
        .map(|e| {
            let state = if is_now(e) {
                "now"
            } else if e.end <= now {
                "past"
            } else if next_today.is_some_and(|n| n.start == e.start) {
                "next"
            } else {
                "later"
            };
            row(e, h24, state)
        })
        .collect();

    let focus_now: Vec<Row> = agenda_rows
        .iter()
        .filter(|r| r.state == "now")
        .cloned()
        .collect();
    let focus_next = next_ev.map(|e| {
        let mut r = row(e, h24, "next");
        if e.start >= tomorrow {
            r.time = format!("Tomorrow {}", r.time);
        }
        r
    });
    let remaining_today = timed.iter().any(|e| e.end > now);
    let idle_text = if !focus_now.is_empty() {
        String::new()
    } else if next_today.is_some() {
        "Free".into()
    } else if !timed.is_empty() && !remaining_today {
        "Done for the day".into()
    } else {
        "Nothing scheduled".into()
    };

    // --- agenda: the day bar already shows the past, so keep only the most
    // recent finished event in the list (the template hides rows that don't fit).
    let mut agenda = agenda_rows;
    let past = agenda.iter().filter(|r| r.state == "past").count();
    let hidden_past = past.saturating_sub(1);
    agenda.drain(..hidden_past);
    let hidden_later = agenda.len().saturating_sub(MAX_AGENDA_ROWS);
    agenda.truncate(MAX_AGENDA_ROWS);

    // --- summary line -------------------------------------------------------
    let busy = union(
        timed
            .iter()
            .map(|e| (e.start.max(today), e.end.min(tomorrow)))
            .filter(|(s, e)| e > s)
            .collect(),
    );
    let booked: Duration = busy
        .iter()
        .map(|(s, e)| *e - *s)
        .fold(Duration::zero(), |a, b| a + b);
    let mut summary = match timed.len() {
        0 => "No meetings today".to_string(),
        1 => format!("1 event · {}", fmt_duration(booked)),
        n => format!("{n} events · {} booked", fmt_duration(booked)),
    };
    if let Some(&(_, last_end)) = busy.last()
        && last_end > now
        && last_end < tomorrow
    {
        summary.push_str(&format!(" · free from {}", fmt_time(last_end, h24)));
    }

    // --- day bar ------------------------------------------------------------
    let mut start_h = cfg.day_start_hour as i64;
    let mut end_h = cfg.day_end_hour as i64;
    for (s, e) in &busy {
        start_h = start_h.min(((*s - today).num_minutes() / 60).max(0));
        end_h = end_h.max((((*e - today).num_minutes() + 59) / 60).min(24));
    }
    let bar_start = today + Duration::hours(start_h);
    let bar_end = today + Duration::hours(end_h);
    let span = (bar_end - bar_start).num_seconds() as f64;
    let pct =
        |t: DateTime<Tz>| ((t - bar_start).num_seconds() as f64 / span * 100.0).clamp(0.0, 100.0);
    let label_every = if end_h - start_h > 12 { 3 } else { 2 };
    let daybar = DayBar {
        start_epoch: bar_start.timestamp(),
        end_epoch: bar_end.timestamp(),
        ticks: (start_h..=end_h)
            .map(|h| Tick {
                pct: pct(today + Duration::hours(h)),
                label: if h % label_every == 0 && h > start_h && h < end_h {
                    if h24 {
                        format!("{h:02}")
                    } else {
                        format!("{}{}", (h + 11) % 12 + 1, if h < 12 { "a" } else { "p" })
                    }
                } else {
                    String::new()
                },
            })
            .collect(),
        blocks: busy
            .iter()
            .filter(|(s, e)| *e > bar_start && *s < bar_end)
            .map(|(s, e)| Block {
                left: pct(*s),
                width: (pct(*e) - pct(*s)).max(0.6),
                past: *e <= now,
            })
            .collect(),
    };

    // --- weather --------------------------------------------------------------
    let weather = inp.weather.map(|w| {
        let (label, icon) = describe(w.code, w.is_day);
        let speed = if cfg.units == crate::config::Units::Imperial {
            "mph"
        } else {
            "km/h"
        };
        WeatherView {
            temp: temp(w.temp),
            label: label.into(),
            icon,
            feels: format!("Feels {}", temp(w.feels_like)),
            hi: temp(w.today.max),
            lo: temp(w.today.min),
            precip: format!("{}%", w.today.precip_prob),
            wind: format!("{} {speed}", w.wind.round() as i64),
            sunrise: w
                .today
                .sunrise
                .map(|t| fmt_time(t, h24))
                .unwrap_or_default(),
            sunset: w.today.sunset.map(|t| fmt_time(t, h24)).unwrap_or_default(),
            hours: w
                .hourly
                .iter()
                .filter(|h| h.time > now && h.time.hour() % 2 == 0)
                .take(7)
                .map(|h| HourView {
                    label: if h24 {
                        format!("{:02}", h.time.hour())
                    } else {
                        fmt_time(h.time, false)
                    },
                    icon: describe(h.code, h.is_day).1,
                    temp: temp(h.temp),
                    precip: if h.precip_prob >= 10 {
                        format!("{}%", h.precip_prob)
                    } else {
                        String::new()
                    },
                })
                .collect(),
        }
    });

    // --- tomorrow -------------------------------------------------------------
    let mut tmr: Vec<&Event> = inp
        .events
        .iter()
        .filter(|e| e.overlaps(tomorrow, day_after))
        .collect();
    tmr.sort_by_key(|e| (e.start, e.end));
    let tmr_timed: Vec<Row> = tmr
        .iter()
        .filter(|e| !e.all_day)
        .map(|e| row(e, h24, "later"))
        .collect();
    let tomorrow_view = Tomorrow {
        weekday: tomorrow.format("%A").to_string(),
        all_day: tmr
            .iter()
            .filter(|e| e.all_day)
            .map(|e| e.title.clone())
            .collect(),
        more: tmr_timed.len().saturating_sub(MAX_TOMORROW_ROWS),
        events: tmr_timed.into_iter().take(MAX_TOMORROW_ROWS).collect(),
        weather: inp
            .weather
            .and_then(|w| w.tomorrow.as_ref())
            .map(|d| {
                let rain = if d.precip_prob >= 30 {
                    format!(" · {}% rain", d.precip_prob)
                } else {
                    String::new()
                };
                format!(
                    "{} {} / {}{rain}",
                    describe(d.code, true).0,
                    temp(d.max),
                    temp(d.min)
                )
            })
            .unwrap_or_default(),
        weather_icon: inp
            .weather
            .and_then(|w| w.tomorrow.as_ref())
            .map(|d| describe(d.code, true).1)
            .unwrap_or(""),
    };

    // --- tasks ----------------------------------------------------------------
    let max_tasks = cfg.tasks.as_ref().map_or(8, |t| t.max);
    let (tasks, tasks_more) = match inp.tasks {
        Some(t) => (
            Some(t.iter().take(max_tasks).cloned().collect()),
            t.len().saturating_sub(max_tasks),
        ),
        None => (None, 0),
    };

    // --- when must the screen redraw even if no data changes? -------------------
    let mut next_change = tomorrow;
    for e in inp.events {
        for t in [e.start, e.end] {
            if t > now && t < next_change {
                next_change = t;
            }
        }
    }
    let next_hour = day_start(now) + Duration::hours(now.hour() as i64 + 1);
    if inp.weather.is_some() && next_hour < next_change {
        next_change = next_hour; // hourly forecast strip moves on
    }

    let mut view = View {
        version: String::new(),
        now_epoch: now.timestamp(),
        time_str: fmt_time(now, h24),
        next_change_epoch: next_change.timestamp(),
        poll_seconds: cfg.poll_seconds,
        clock_24h: h24,
        utc_offset: now.offset().fix().local_minus_utc(),
        weekday: now.format("%A").to_string(),
        date: format!("{} {}", now.day(), now.format("%B %Y")),
        location: cfg
            .location
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_default(),
        summary,
        focus: Focus {
            now: focus_now,
            next: focus_next,
            idle_text,
        },
        all_day: all_day_today.iter().map(|e| row(e, h24, "now")).collect(),
        agenda,
        agenda_hidden_past: hidden_past,
        agenda_hidden_later: hidden_later,
        daybar,
        weather,
        tomorrow: tomorrow_view,
        tasks,
        tasks_more,
        warnings: inp.warnings,
    };
    view.version = version_of(&view);
    view
}

/// Hash of everything except the ticking clock.
fn version_of(v: &View) -> String {
    let mut stable = v.clone();
    stable.now_epoch = 0;
    stable.time_str.clear();
    let json = serde_json::to_string(&stable).unwrap_or_default();
    let mut h = DefaultHasher::new();
    json.hash(&mut h);
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, TimeZone};

    const TZ: Tz = chrono_tz::Europe::London;

    fn at(h: u32, m: u32) -> DateTime<Tz> {
        TZ.with_ymd_and_hms(2026, 11, 17, h, m, 0).unwrap()
    }
    fn ev(title: &str, s: DateTime<Tz>, e: DateTime<Tz>) -> Event {
        Event {
            title: title.into(),
            start: s,
            end: e,
            all_day: false,
            calendar: "C".into(),
            location: String::new(),
        }
    }
    fn events() -> Vec<Event> {
        let d = NaiveDate::from_ymd_opt(2026, 11, 17).unwrap();
        vec![
            ev("Standup", at(9, 30), at(9, 45)),
            ev("Design review", at(10, 0), at(11, 0)),
            ev("Overlap", at(10, 30), at(11, 30)),
            ev("Lunch", at(12, 30), at(13, 30)),
            Event {
                title: "Holiday".into(),
                start: localize(&TZ, d.and_time(NaiveTime::MIN)),
                end: localize(&TZ, d.succ_opt().unwrap().and_time(NaiveTime::MIN)),
                all_day: true,
                calendar: "C".into(),
                location: String::new(),
            },
            ev(
                "Tomorrow thing",
                at(9, 0) + Duration::days(1),
                at(10, 0) + Duration::days(1),
            ),
        ]
    }
    fn build_at(now: DateTime<Tz>, evs: &[Event]) -> View {
        let cfg = Config::default();
        build(Inputs {
            now,
            config: &cfg,
            events: evs,
            weather: None,
            tasks: None,
            warnings: vec![],
        })
    }

    #[test]
    fn now_next_and_summary() {
        let evs = events();
        let v = build_at(at(10, 40), &evs);
        let now: Vec<_> = v.focus.now.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(now, ["Design review", "Overlap"]);
        assert_eq!(v.focus.next.as_ref().unwrap().title, "Lunch");
        assert_eq!(v.agenda_hidden_past, 0); // only Standup is past
        assert_eq!(v.agenda[0].state, "past");
        assert_eq!(v.agenda[3].state, "next");
        let late = build_at(at(15, 0), &evs);
        assert_eq!((late.agenda_hidden_past, late.agenda.len()), (3, 1));
        assert_eq!(v.all_day[0].title, "Holiday");
        // 15m + 1h30m (merged overlap) + 1h
        assert_eq!(v.summary, "4 events · 2h 45m booked · free from 13:30");
        assert_eq!(v.next_change_epoch, at(11, 0).timestamp());
        assert_eq!(v.daybar.blocks.len(), 3);
    }

    #[test]
    fn evening_rolls_to_tomorrow() {
        let evs = events();
        let v = build_at(at(18, 0), &evs);
        assert_eq!(v.focus.idle_text, "Done for the day");
        assert_eq!(v.focus.next.as_ref().unwrap().time, "Tomorrow 09:00–10:00");
        assert_eq!(v.tomorrow.events.len(), 1);
        assert!(!v.summary.contains("free from"));
    }

    #[test]
    fn version_ignores_clock_but_not_state() {
        let evs = events();
        assert_eq!(
            build_at(at(10, 40), &evs).version,
            build_at(at(10, 41), &evs).version
        );
        assert_ne!(
            build_at(at(10, 40), &evs).version,
            build_at(at(11, 1), &evs).version
        );
    }

    #[test]
    fn twelve_hour_format() {
        assert_eq!(fmt_time(at(9, 0), false), "9am");
        assert_eq!(fmt_time(at(13, 5), false), "1:05pm");
        assert_eq!(fmt_duration(Duration::minutes(135)), "2h 15m");
    }
}
