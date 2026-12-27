//! Show whatever something else sends: your phone (an iOS Shortcut),
//! Home Assistant, a cron job… POST text or JSON to
//! `/api/push/<id>?token=…` (the Settings page shows the URL).
//!
//! ```yaml
//! - type: push
//!   id: steps
//!   title: Steps today
//!   show: number
//! ```
//!
//! Text bodies show as text (or one item per line with `show: list`); JSON
//! bodies use the same `value` / `items` paths as `http`. The last push is
//! saved and restored after a restart. Panel: `main`.

use chrono::Utc;
use serde_json::Value;

use super::display::{Shown, with_display_fields};
use crate::core::prelude::*;

with_display_fields! {
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct PushConfig {
        /// Warn in the footer if nothing has arrived for this long, e.g. 2h.
        pub stale_after: Option<String>,
    }
}

pub struct Push {
    cfg: PushConfig,
    stale_after: Option<u64>,
    tz: Tz,
    clock_24h: bool,
}

pub struct Pushed {
    shown: Shown,
    received: DateTime<Utc>,
}

impl Source for Push {
    const KIND: &'static str = "push";
    const DESCRIPTION: &'static str = "Show text or JSON sent by your phone, Home Assistant or a script (POST to the push URL on the Settings page). Panel: main.";
    const EXAMPLE: &'static str = "- type: push\n  id: steps\n  title: Steps today\n  show: number          # number | text | list\n  # stale_after: 6h";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[super::display::TEMPLATE];
    const CSS: &'static str = super::display::CSS;
    const PULLS: bool = false;
    const ACCEPTS_PUSH: bool = true;

    type Config = PushConfig;
    type Data = Pushed;

    fn new(cfg: PushConfig, core: &Config) -> anyhow::Result<Self> {
        let stale_after = cfg
            .stale_after
            .as_deref()
            .map(super::display::parse_every)
            .transpose()?;
        Ok(Self {
            cfg,
            stale_after,
            tz: core.tz()?,
            clock_24h: core.clock_24h,
        })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(3600) // unused: data is pushed
    }

    async fn fetch(&self, _ctx: &FetchCtx) -> anyhow::Result<Pushed> {
        anyhow::bail!("push integrations receive data, they don't fetch it")
    }

    fn parse_push(&self, body: &[u8], received: DateTime<Utc>) -> anyhow::Result<Pushed> {
        let text =
            std::str::from_utf8(body).map_err(|_| anyhow::anyhow!("body is not UTF-8 text"))?;
        let t = text.trim();
        let doc = match serde_json::from_str::<Value>(t) {
            Ok(v) if t.starts_with('{') || t.starts_with('[') || t.starts_with('"') => v,
            _ if self.cfg.show == super::display::Show::List => Value::Array(
                t.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.into()))
                    .collect(),
            ),
            _ => Value::String(t.to_string()),
        };
        Ok(Pushed {
            shown: self.cfg.display().show(&doc)?,
            received,
        })
    }

    fn demo(&self, _now: DateTime<Tz>) -> Option<Pushed> {
        let doc = match self.cfg.show {
            super::display::Show::List => {
                serde_json::json!(["First pushed item", "Second pushed item"])
            }
            super::display::Show::Number => serde_json::json!(8421),
            _ => serde_json::json!("Pushed text appears here"),
        };
        let mut d = self.cfg.display();
        d.value = None;
        d.items = None;
        Some(Pushed {
            shown: d.show(&doc).ok()?,
            received: Utc::now(),
        })
    }

    fn panels(&self, data: &Pushed, _ctx: &RenderCtx) -> Vec<Panel> {
        vec![self.cfg.display().panel(&data.shown)]
    }

    fn warnings(&self, data: &Pushed) -> Vec<String> {
        match self.stale_after {
            Some(s) if (Utc::now() - data.received).num_seconds() > s as i64 => {
                let t = data.received.with_timezone(&self.tz);
                let label = if self.cfg.title.is_empty() {
                    "Pushed data".to_string()
                } else {
                    self.cfg.title.clone()
                };
                vec![format!(
                    "{label} last updated {} {}",
                    t.format("%a"),
                    crate::core::time::fmt_time(t, self.clock_24h)
                )]
            }
            _ => vec![],
        }
    }
}
