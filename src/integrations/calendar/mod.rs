//! Calendars from private iCal (.ics) links: Google, Outlook, iCloud, Fastmail…
//!
//! Panels: `focus` (now/next), `daybar` (shape of the day), `agenda`, `tomorrow`.

pub mod colors;
pub mod companion;
mod demo;
pub mod ical;
mod panels;

use std::collections::HashMap;
use std::sync::Mutex;

use crate::core::config::expand_env;
use crate::core::prelude::*;

pub use ical::Event;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarConfig {
    #[serde(default)]
    pub feeds: Vec<Feed>,
    /// Range of the day bar; widened automatically for early/late events.
    #[serde(default = "default_start")]
    pub day_start_hour: u32,
    #[serde(default = "default_end")]
    pub day_end_hour: u32,
    #[serde(default = "default_refresh")]
    pub refresh_minutes: u64,
    /// A little animal that walks along the day bar, e.g. `companion: pig`.
    pub companion: Option<companion::CompanionSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub name: String,
    /// https:// or webcal:// link. `${ENV_VAR}` references are expanded.
    pub url: String,
    /// Colour on colour screens: #rrggbb or a name (blue, green, purple…).
    pub color: Option<String>,
}

fn default_start() -> u32 {
    7
}
fn default_end() -> u32 {
    22
}
fn default_refresh() -> u64 {
    5
}

pub struct Calendar {
    cfg: CalendarConfig,
    companion: Option<companion::Companion>,
    colors: colors::Colors,
    /// Last good events per feed, so one failing feed doesn't blank the rest.
    cache: Mutex<HashMap<String, Vec<Event>>>,
}

pub struct CalendarData {
    pub events: Vec<Event>,
    pub failed: Vec<String>,
}

impl Source for Calendar {
    const KIND: &'static str = "calendar";
    const DESCRIPTION: &'static str = "Events from private iCal links (Google, Outlook, iCloud…). Panels: focus, daybar, agenda, tomorrow. Views can hide feeds by name.";
    const EXAMPLE: &'static str = r#"- type: calendar
  feeds:
    - name: Personal
      url: https://calendar.google.com/calendar/ical/.../basic.ics
    - name: Work
      url: https://outlook.office365.com/owa/calendar/.../calendar.ics
      color: purple        # on colour screens; optional
  day_start_hour: 7
  day_end_hour: 22"#;
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[
        (
            "calendar/focus.html",
            include_str!("../../../templates/panels/calendar/focus.html"),
        ),
        (
            "calendar/daybar.html",
            include_str!("../../../templates/panels/calendar/daybar.html"),
        ),
        (
            "calendar/agenda.html",
            include_str!("../../../templates/panels/calendar/agenda.html"),
        ),
        (
            "calendar/tomorrow.html",
            include_str!("../../../templates/panels/calendar/tomorrow.html"),
        ),
    ];
    const CSS: &'static str = include_str!("../../../templates/panels/calendar/style.css");

    type Config = CalendarConfig;
    type Data = CalendarData;

    fn new(mut cfg: CalendarConfig, _core: &Config) -> anyhow::Result<Self> {
        if cfg.day_start_hour >= cfg.day_end_hour || cfg.day_end_hour > 24 {
            anyhow::bail!("day_start_hour must be < day_end_hour <= 24");
        }
        for f in &mut cfg.feeds {
            f.url = expand_env(&f.url)?;
        }
        let companion = cfg
            .companion
            .as_ref()
            .map(companion::Companion::new)
            .transpose()?;
        let feeds: Vec<_> = cfg
            .feeds
            .iter()
            .map(|f| (f.name.clone(), f.color.clone()))
            .collect();
        let colors = colors::Colors::new(&feeds)?;
        Ok(Self {
            cfg,
            companion,
            colors,
            cache: Mutex::new(HashMap::new()),
        })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.cfg.refresh_minutes.max(1) * 60)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<CalendarData> {
        let today = day_start(ctx.now());
        let (from, to) = (
            today - ChronoDuration::days(1),
            today + ChronoDuration::days(3),
        );
        let mut failed = Vec::new();
        let mut first_err = None;
        for feed in &self.cfg.feeds {
            match ctx.get_text(&feed.url).await {
                Ok(text) => {
                    let evs =
                        ical::expand(&ical::parse_calendar(&text), &feed.name, &ctx.tz, from, to);
                    tracing::info!("calendar feed {:?}: {} events", feed.name, evs.len());
                    self.cache.lock().unwrap().insert(feed.name.clone(), evs);
                }
                Err(e) => {
                    // Never log the URL: it's a secret.
                    tracing::warn!("calendar feed {:?} failed: {e:#}", feed.name);
                    failed.push(feed.name.clone());
                    first_err.get_or_insert(e);
                }
            }
        }
        let cache = self.cache.lock().unwrap();
        if let Some(e) = first_err.filter(|_| cache.is_empty()) {
            return Err(e);
        }
        let events = ical::dedupe(cache.values().flatten().cloned().collect());
        Ok(CalendarData { events, failed })
    }

    fn demo(&self, now: DateTime<Tz>) -> Option<CalendarData> {
        Some(CalendarData {
            events: demo::events(now),
            failed: vec![],
        })
    }

    fn panels(&self, data: &CalendarData, ctx: &RenderCtx) -> Vec<Panel> {
        // A view can hide feeds by name, e.g. `hide: {calendar: [Work]}` at weekends.
        let visible: Vec<Event>;
        let events = if ctx.hide.is_empty() && ctx.only.is_empty() {
            &data.events
        } else {
            visible = data
                .events
                .iter()
                .filter(|e| !ctx.is_hidden(&e.calendar))
                .cloned()
                .collect();
            &visible
        };
        // Views can hide the companion too: `hide: {calendar: [pig]}`.
        let pet = self
            .companion
            .as_ref()
            .filter(|c| !ctx.hides(&c.animal) && !ctx.hides("companion"));
        panels::build(
            events,
            ctx,
            self.cfg.day_start_hour,
            self.cfg.day_end_hour,
            pet,
            &self.colors,
        )
    }

    fn warnings(&self, data: &CalendarData) -> Vec<String> {
        data.failed
            .iter()
            .map(|f| format!("{f} calendar offline"))
            .collect()
    }
}
