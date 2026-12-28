//! Calendar panels. Anything that ticks every minute ("in 12 min") is
//! rendered client-side from epoch timestamps, so panel data — and the page
//! version — only changes when an event starts or ends.

use serde::Serialize;

use super::Event;
use super::colors::Colors;
use crate::core::prelude::*;
use crate::core::time::fmt_duration;

const MAX_AGENDA_ROWS: usize = 12;
const MAX_TOMORROW_ROWS: usize = 3;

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
    /// The calendar's colour (colour screens).
    pub color: String,
    pub duration: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Chip {
    pub title: String,
    pub color: String,
}

#[derive(Debug, Serialize)]
struct Focus {
    now: Vec<Row>,
    next: Option<Row>,
    /// "Free" | "Done for the day" | "Nothing scheduled" | "" (when busy)
    idle_text: &'static str,
}

#[derive(Debug, Serialize)]
struct DayBar {
    start_epoch: i64,
    end_epoch: i64,
    ticks: Vec<Tick>,
    blocks: Vec<Block>,
    summary: String,
    /// The little animal walking along the bar, if configured.
    pet: Option<super::companion::CompanionView>,
}

#[derive(Debug, Serialize)]
struct Tick {
    pct: f64,
    label: String,
}

#[derive(Debug, Serialize)]
struct Block {
    left: f64,
    width: f64,
    past: bool,
    color: String,
}

#[derive(Debug, Serialize)]
struct Agenda {
    all_day: Vec<Chip>,
    rows: Vec<Row>,
    hidden_past: usize,
    hidden_later: usize,
}

#[derive(Debug, Serialize)]
struct Tomorrow {
    weekday: String,
    all_day: Vec<Chip>,
    rows: Vec<Row>,
    more: usize,
}

fn row(e: &Event, ctx: &RenderCtx, state: &'static str, colors: &Colors) -> Row {
    let (s, en) = if e.all_day {
        (String::new(), String::new())
    } else {
        (ctx.time(e.start), ctx.time(e.end))
    };
    Row {
        title: e.title.clone(),
        time: if e.all_day {
            String::new()
        } else if e.start == e.end {
            s.clone()
        } else {
            format!("{s}–{en}")
        },
        start_str: s,
        end_str: en,
        start_epoch: e.start.timestamp(),
        end_epoch: e.end.timestamp(),
        state,
        location: e.location.clone(),
        calendar: e.calendar.clone(),
        color: colors.get(&e.calendar),
        duration: if e.all_day {
            String::new()
        } else {
            fmt_duration(e.end - e.start)
        },
    }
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

pub fn build(
    events: &[Event],
    ctx: &RenderCtx,
    day_start_hour: u32,
    day_end_hour: u32,
    companion: Option<&super::companion::Companion>,
    colors: &Colors,
) -> Vec<Panel> {
    let now = ctx.now;
    let today = ctx.today();
    let tomorrow = next_day(now);
    let day_after = next_day(tomorrow);

    let todays: Vec<&Event> = events
        .iter()
        .filter(|e| e.overlaps(today, tomorrow))
        .collect();
    let mut timed: Vec<&Event> = todays.iter().copied().filter(|e| !e.all_day).collect();
    timed.sort_by_key(|e| (e.start, e.end));

    // Next time anything on these panels changes state.
    let boundary = events
        .iter()
        .flat_map(|e| [e.start, e.end])
        .filter(|t| *t > now)
        .min();

    // --- focus: now / next -------------------------------------------------
    let is_now = |e: &Event| e.start <= now && now < e.end;
    let next_ev = events
        .iter()
        .filter(|e| !e.all_day && e.start > now && e.start < day_after)
        .min_by_key(|e| e.start);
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
            row(e, ctx, state, colors)
        })
        .collect();

    let focus_now: Vec<Row> = agenda_rows
        .iter()
        .filter(|r| r.state == "now")
        .cloned()
        .collect();
    let focus_next = next_ev.map(|e| {
        let mut r = row(e, ctx, "next", colors);
        if e.start >= tomorrow {
            r.time = format!("Tomorrow {}", r.time);
        }
        r
    });
    let idle_text = if !focus_now.is_empty() {
        ""
    } else if next_today.is_some() {
        "Free"
    } else if !timed.is_empty() && timed.iter().all(|e| e.end <= now) {
        "Done for the day"
    } else {
        "Nothing scheduled"
    };

    // --- agenda: the day bar already shows the past, so keep only the most
    // recent finished event (the page hides rows that don't fit) ------------
    let mut rows = agenda_rows;
    let hidden_past = rows
        .iter()
        .filter(|r| r.state == "past")
        .count()
        .saturating_sub(1);
    rows.drain(..hidden_past);
    let hidden_later = rows.len().saturating_sub(MAX_AGENDA_ROWS);
    rows.truncate(MAX_AGENDA_ROWS);

    // --- day bar ----------------------------------------------------------------
    let busy = union(
        timed
            .iter()
            .map(|e| (e.start.max(today), e.end.min(tomorrow)))
            .filter(|(s, e)| e > s)
            .collect(),
    );
    let booked = busy
        .iter()
        .fold(ChronoDuration::zero(), |a, (s, e)| a + (*e - *s));
    let mut summary = match timed.len() {
        0 => "No meetings today".to_string(),
        1 => format!("1 event · {}", fmt_duration(booked)),
        n => format!("{n} events · {} booked", fmt_duration(booked)),
    };
    if let Some(&(_, last_end)) = busy.last()
        && last_end > now
        && last_end < tomorrow
    {
        summary.push_str(&format!(" · free from {}", ctx.time(last_end)));
    }

    let mut start_h = day_start_hour as i64;
    let mut end_h = day_end_hour as i64;
    for (s, e) in &busy {
        start_h = start_h.min(((*s - today).num_minutes() / 60).max(0));
        end_h = end_h.max((((*e - today).num_minutes() + 59) / 60).min(24));
    }
    let bar_start = today + ChronoDuration::hours(start_h);
    let bar_end = today + ChronoDuration::hours(end_h);
    let span = (bar_end - bar_start).num_seconds() as f64;
    let pct =
        |t: DateTime<Tz>| ((t - bar_start).num_seconds() as f64 / span * 100.0).clamp(0.0, 100.0);
    let label_every = if end_h - start_h > 12 { 3 } else { 2 };
    let (pet, pet_change) = match companion {
        Some(c) => {
            let (state, next) = c.state(now, &timed);
            (Some(c.view(state)), next)
        }
        None => (None, None),
    };
    let daybar_change = [boundary, pet_change].into_iter().flatten().min();
    let daybar = DayBar {
        pet,
        start_epoch: bar_start.timestamp(),
        end_epoch: bar_end.timestamp(),
        ticks: (start_h + 1..end_h)
            .filter(|h| h % label_every == 0)
            .map(|h| Tick {
                pct: pct(today + ChronoDuration::hours(h)),
                label: if ctx.clock_24h {
                    format!("{h:02}")
                } else {
                    format!("{}{}", (h + 11) % 12 + 1, if h < 12 { "a" } else { "p" })
                },
            })
            .collect(),
        // One run of blocks per calendar, in its colour. On e-ink they're all
        // black, which looks the same as the merged `busy` intervals.
        blocks: {
            let mut cals: Vec<&str> = timed.iter().map(|e| e.calendar.as_str()).collect();
            cals.sort();
            cals.dedup();
            cals.into_iter()
                .flat_map(|cal| {
                    let color = colors.get(cal);
                    union(
                        timed
                            .iter()
                            .filter(|e| e.calendar == cal)
                            .map(|e| (e.start.max(today), e.end.min(tomorrow)))
                            .filter(|(s, e)| e > s)
                            .collect(),
                    )
                    .into_iter()
                    .filter(|(s, e)| *e > bar_start && *s < bar_end)
                    .map(move |(s, e)| Block {
                        left: pct(s),
                        width: (pct(e) - pct(s)).max(0.6),
                        past: e <= now,
                        color: color.clone(),
                    })
                    .collect::<Vec<_>>()
                })
                .collect()
        },
        summary,
    };

    // --- tomorrow ------------------------------------------------------------
    let mut tmr: Vec<&Event> = events
        .iter()
        .filter(|e| e.overlaps(tomorrow, day_after))
        .collect();
    tmr.sort_by_key(|e| (e.start, e.end));
    let tmr_rows: Vec<Row> = tmr
        .iter()
        .filter(|e| !e.all_day)
        .map(|e| row(e, ctx, "later", colors))
        .collect();
    let tomorrow_panel = Tomorrow {
        weekday: tomorrow.format("%A").to_string(),
        all_day: tmr
            .iter()
            .filter(|e| e.all_day)
            .map(|e| Chip {
                title: e.title.clone(),
                color: colors.get(&e.calendar),
            })
            .collect(),
        more: tmr_rows.len().saturating_sub(MAX_TOMORROW_ROWS),
        rows: tmr_rows.into_iter().take(MAX_TOMORROW_ROWS).collect(),
    };

    let all_day = todays
        .iter()
        .filter(|e| e.all_day)
        .map(|e| Chip {
            title: e.title.clone(),
            color: colors.get(&e.calendar),
        })
        .collect();
    vec![
        Panel::new(
            "focus",
            "calendar/focus.html",
            Focus {
                now: focus_now,
                next: focus_next,
                idle_text,
            },
        )
        .changes_at(boundary),
        Panel::new("daybar", "calendar/daybar.html", daybar).changes_at(daybar_change),
        Panel::new(
            "agenda",
            "calendar/agenda.html",
            Agenda {
                all_day,
                rows,
                hidden_past,
                hidden_later,
            },
        )
        .changes_at(boundary)
        .grow(),
        Panel::new("tomorrow", "calendar/tomorrow.html", tomorrow_panel),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Units;
    use chrono::{NaiveDate, NaiveTime, TimeZone};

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
                at(9, 0) + ChronoDuration::days(1),
                at(10, 0) + ChronoDuration::days(1),
            ),
        ]
    }
    fn panels_at(now: DateTime<Tz>) -> std::collections::HashMap<&'static str, Panel> {
        let ctx = RenderCtx {
            now,
            clock_24h: true,
            units: Units::Metric,
            hide: vec![],
            only: vec![],
        };
        build(&events(), &ctx, 7, 22, None, &Colors::default())
            .into_iter()
            .map(|p| (p.name, p))
            .collect()
    }

    #[test]
    fn now_next_and_summary() {
        let p = panels_at(at(10, 40));
        let f = &p["focus"].data;
        let now: Vec<_> = f["now"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap())
            .collect();
        assert_eq!(now, ["Design review", "Overlap"]);
        assert_eq!(f["next"]["title"], "Lunch");
        let a = &p["agenda"].data;
        assert_eq!(a["rows"][0]["state"], "past");
        assert_eq!(a["rows"][3]["state"], "next");
        assert_eq!(a["all_day"][0]["title"], "Holiday");
        // 15m + 1h30m (merged overlap) + 1h
        assert_eq!(
            p["daybar"].data["summary"],
            "4 events · 2h 45m booked · free from 13:30"
        );
        assert_eq!(p["focus"].next_change, Some(at(11, 0)));
        assert_eq!(p["daybar"].data["blocks"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn past_events_collapse() {
        let a = &panels_at(at(15, 0))["agenda"].data;
        assert_eq!(a["hidden_past"], 3);
        assert_eq!(a["rows"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn evening_rolls_to_tomorrow() {
        let p = panels_at(at(18, 0));
        assert_eq!(p["focus"].data["idle_text"], "Done for the day");
        assert_eq!(p["focus"].data["next"]["time"], "Tomorrow 09:00–10:00");
        assert_eq!(p["tomorrow"].data["rows"].as_array().unwrap().len(), 1);
        assert!(
            !p["daybar"].data["summary"]
                .as_str()
                .unwrap()
                .contains("free from")
        );
    }

    #[test]
    fn data_is_stable_between_boundaries() {
        // Same data at 10:40 and 10:41 → no redraw; different after 11:00.
        let d = |t| serde_json::to_string(&panels_at(t)["agenda"].data).unwrap();
        assert_eq!(d(at(10, 40)), d(at(10, 41)));
        assert_ne!(d(at(10, 40)), d(at(11, 1)));
    }
}
