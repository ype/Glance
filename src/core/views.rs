//! Views: named variants of the dashboard that switch on by day and time,
//! e.g. a weekend view without the work calendar.
//!
//! ```yaml
//! views:
//!   - name: Weekend
//!     when:
//!       - days: [fri]
//!         from: "18:00"
//!       - days: [sat, sun]
//!     hide:
//!       calendar: [Work]      # <integration id>: [names it understands]
//!     only:
//!       reminders: [Groceries]  # show just these; hide everything else
//!     layout:
//!       side: [reminders.list]  # only the regions listed change
//! ```
//!
//! The first view whose `when` matches is active; with none, the base config
//! applies. Each integration decides what `hide` names mean (calendar feeds,
//! reminder lists…) via `RenderCtx::is_hidden`.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use chrono::{DateTime, Datelike, Duration, NaiveTime, Weekday};
use chrono_tz::Tz;
use serde::Deserialize;

use super::config::Layout;
use super::time::{day_start, localize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub name: String,
    /// When this view is active: any of these rules.
    pub when: Vec<When>,
    /// Per integration id, names to hide (feeds, lists…).
    #[serde(default)]
    pub hide: BTreeMap<String, Vec<String>>,
    /// Per integration id, the only names to show; everything else is hidden.
    #[serde(default)]
    pub only: BTreeMap<String, Vec<String>>,
    /// Regions to replace; unlisted regions keep the base layout.
    #[serde(default)]
    pub layout: ViewLayout,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// e.g. [sat, sun], or the shorthands `weekdays` / `weekend`.
    pub days: Vec<String>,
    /// "HH:MM", start of the window on each of those days (default 00:00).
    pub from: Option<String>,
    /// "HH:MM", end of the window (default end of day). May be earlier than
    /// `from` to run past midnight, e.g. from "22:00" to "06:00".
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewLayout {
    pub header: Option<Vec<String>>,
    pub hero: Option<Vec<String>>,
    pub timeline: Option<Vec<String>>,
    pub main: Option<Vec<String>>,
    pub side: Option<Vec<String>>,
    pub strip: Option<Vec<String>>,
}

impl ViewLayout {
    /// The base layout with this view's regions swapped in.
    pub fn apply(&self, base: &Layout) -> Layout {
        let pick =
            |v: &Option<Vec<String>>, b: &Vec<String>| v.clone().unwrap_or_else(|| b.clone());
        Layout {
            header: pick(&self.header, &base.header),
            hero: pick(&self.hero, &base.hero),
            timeline: pick(&self.timeline, &base.timeline),
            main: pick(&self.main, &base.main),
            side: pick(&self.side, &base.side),
            strip: pick(&self.strip, &base.strip),
        }
    }
}

fn parse_days(days: &[String]) -> anyhow::Result<Vec<Weekday>> {
    use Weekday::*;
    let mut out = Vec::new();
    for d in days {
        let d = d.trim().to_lowercase();
        match d.as_str() {
            "weekdays" => out.extend([Mon, Tue, Wed, Thu, Fri]),
            "weekend" | "weekends" => out.extend([Sat, Sun]),
            "everyday" | "daily" => out.extend([Mon, Tue, Wed, Thu, Fri, Sat, Sun]),
            _ => out.push(d.parse::<Weekday>().map_err(|_| {
                anyhow::anyhow!("unknown day {d:?} (use mon…sun, weekdays or weekend)")
            })?),
        }
    }
    if out.is_empty() {
        bail!("`days` is empty");
    }
    Ok(out)
}

fn parse_time(t: &Option<String>) -> anyhow::Result<Option<NaiveTime>> {
    t.as_deref()
        .map(|s| {
            NaiveTime::parse_from_str(s.trim(), "%H:%M")
                .with_context(|| format!("time {s:?} should look like \"18:00\""))
        })
        .transpose()
}

impl When {
    /// Concrete windows on `day` (local midnight) as [start, end).
    fn windows_on(&self, day: DateTime<Tz>) -> anyhow::Result<Vec<(DateTime<Tz>, DateTime<Tz>)>> {
        let days = parse_days(&self.days)?;
        if !days.contains(&day.weekday()) {
            return Ok(vec![]);
        }
        let tz = day.timezone();
        let at = |t: NaiveTime| localize(&tz, day.date_naive().and_time(t));
        let start = parse_time(&self.from)?.map_or(day, at);
        let next_midnight = day_start(day + Duration::hours(36));
        Ok(match parse_time(&self.to)?.map(at) {
            None => vec![(start, next_midnight)],
            Some(end) if end > start => vec![(start, end)],
            // Wraps past midnight: until `to` on the following day.
            Some(end) => vec![(start, end + Duration::days(1))],
        })
    }

    fn matches(&self, now: DateTime<Tz>) -> bool {
        // Check today's windows and yesterday's (for ones that run past midnight).
        let today = day_start(now);
        [day_start(today - Duration::hours(12)), today]
            .into_iter()
            .any(|d| {
                self.windows_on(d)
                    .unwrap_or_default()
                    .iter()
                    .any(|(s, e)| *s <= now && now < *e)
            })
    }
}

impl View {
    pub fn validate(&self, integration_ids: &[&str]) -> anyhow::Result<()> {
        let ctx = || format!("view {:?}", self.name);
        if self.when.is_empty() {
            bail!("{}: `when` is empty", ctx());
        }
        for w in &self.when {
            parse_days(&w.days).with_context(ctx)?;
            parse_time(&w.from).with_context(ctx)?;
            parse_time(&w.to).with_context(ctx)?;
        }
        for (key, map) in [("hide", &self.hide), ("only", &self.only)] {
            for id in map.keys() {
                if !integration_ids.contains(&id.as_str()) {
                    bail!(
                        "{}: `{key}` names {id:?}, which isn't an integration id ({})",
                        ctx(),
                        integration_ids.join(", ")
                    );
                }
            }
        }
        Ok(())
    }

    pub fn is_active(&self, now: DateTime<Tz>) -> bool {
        self.when.iter().any(|w| w.matches(now))
    }

    /// Times in the next two days when this view could switch on or off.
    fn boundaries(&self, now: DateTime<Tz>) -> Vec<DateTime<Tz>> {
        let today = day_start(now);
        let days = [
            day_start(today - Duration::hours(12)),
            today,
            day_start(today + Duration::hours(36)),
        ];
        self.when
            .iter()
            .flat_map(|w| {
                days.iter()
                    .flat_map(|d| w.windows_on(*d).unwrap_or_default())
            })
            .flat_map(|(s, e)| [s, e])
            .collect()
    }
}

/// The first view active at `now`, if any.
pub fn active(views: &[View], now: DateTime<Tz>) -> Option<&View> {
    views.iter().find(|v| v.is_active(now))
}

/// The next time after `now` at which the active view may change.
pub fn next_change(views: &[View], now: DateTime<Tz>) -> Option<DateTime<Tz>> {
    views
        .iter()
        .flat_map(|v| v.boundaries(now))
        .filter(|t| *t > now)
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const TZ: Tz = chrono_tz::Europe::London;

    fn at(d: u32, h: u32, m: u32) -> DateTime<Tz> {
        // November 2026: the 27th is a Friday.
        TZ.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap()
    }

    fn views(yaml: &str) -> Vec<View> {
        serde_yaml::from_str(yaml).unwrap()
    }

    const WEEKEND: &str = r#"
- name: Weekend
  when:
    - days: [fri]
      from: "18:00"
    - days: [weekend]
  hide:
    calendar: [Work]
  layout:
    side: [reminders.list]
"#;

    #[test]
    fn weekend_from_friday_evening() {
        let v = views(WEEKEND);
        let name = |t| active(&v, t).map(|v| v.name.as_str());
        assert_eq!(name(at(27, 17, 59)), None); // Friday afternoon
        assert_eq!(name(at(27, 18, 0)), Some("Weekend"));
        assert_eq!(name(at(28, 12, 0)), Some("Weekend")); // Saturday
        assert_eq!(name(at(29, 23, 59)), Some("Weekend")); // Sunday night
        assert_eq!(name(at(30, 0, 0)), None); // Monday
    }

    #[test]
    fn redraws_at_the_switch() {
        let v = views(WEEKEND);
        assert_eq!(next_change(&v, at(27, 9, 0)), Some(at(27, 18, 0)));
        // Saturday's window ends at midnight; Sunday's starts there too.
        assert_eq!(next_change(&v, at(28, 9, 0)), Some(at(29, 0, 0)));
    }

    #[test]
    fn windows_past_midnight() {
        let v = views(
            "- name: Night\n  when:\n    - days: [everyday]\n      from: \"22:00\"\n      to: \"06:00\"\n",
        );
        assert!(active(&v, at(27, 23, 0)).is_some());
        assert!(active(&v, at(28, 5, 59)).is_some());
        assert!(active(&v, at(28, 6, 0)).is_none());
        assert!(active(&v, at(28, 21, 59)).is_none());
    }

    #[test]
    fn only_is_validated_like_hide() {
        let ids = ["calendar", "reminders"];
        let ok = views("- name: W\n  when: [{days: [sat]}]\n  only: {reminders: [Groceries]}\n");
        assert!(ok[0].validate(&ids).is_ok());
        let bad = views("- name: W\n  when: [{days: [sat]}]\n  only: {reminder: [Groceries]}\n");
        assert!(
            bad[0]
                .validate(&ids)
                .unwrap_err()
                .to_string()
                .contains("`only` names \"reminder\"")
        );
    }

    #[test]
    fn layout_overrides_only_listed_regions() {
        let base = Layout::default();
        let l = views(WEEKEND)[0].layout.apply(&base);
        assert_eq!(l.side, vec!["reminders.list"]);
        assert_eq!(l.main, base.main);
    }

    #[test]
    fn validation_catches_typos() {
        let ids = ["calendar", "reminders"];
        assert!(views(WEEKEND)[0].validate(&ids).is_ok());
        let bad = |y: &str| views(y)[0].validate(&ids).unwrap_err().to_string();
        assert!(
            views("- name: X\n  when: [{days: [saturday]}]\n")[0]
                .validate(&ids)
                .is_ok()
        );
        assert!(bad("- name: X\n  when: [{days: [funday]}]\n").contains("view \"X\""));
        assert!(bad("- name: X\n  when: [{days: [sat], from: \"6pm\"}]\n").contains("view \"X\""));
        assert!(
            bad("- name: X\n  when: [{days: [sat]}]\n  hide: {calender: [Work]}\n")
                .contains("isn't an integration id")
        );
    }
}
