//! Show data from any JSON API, configured entirely in YAML.
//!
//! ```yaml
//! - type: http
//!   id: bitcoin
//!   url: https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=usd
//!   every: 15m
//!   title: Bitcoin
//!   value: bitcoin.usd
//!   prefix: "$"
//! ```
//!
//! Panel: `main` (put `bitcoin` or `bitcoin.main` in the layout).

use std::collections::BTreeMap;

use serde_json::Value;

use super::display::{Shown, with_display_fields};
use crate::core::config::expand_env;
use crate::core::prelude::*;

with_display_fields! {
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct HttpConfig {
        /// The URL to GET. `${ENV_VAR}` references are expanded.
        pub url: String,
        /// Extra request headers, e.g. `Authorization: Bearer ${TOKEN}`.
        #[serde(default)]
        pub headers: BTreeMap<String, String>,
        /// How often to fetch, e.g. 30s, 15m, 1h (default 15m).
        #[serde(default = "default_every")]
        pub every: String,
    }
}

fn default_every() -> String {
    "15m".into()
}

pub struct Http {
    cfg: HttpConfig,
    url: String,
    headers: Vec<(String, String)>,
    every: u64,
}

impl Source for Http {
    const KIND: &'static str = "http";
    const DESCRIPTION: &'static str = "Any JSON API, no code: pick values with paths like data.price and show a number, text or a list. Panel: main.";
    const EXAMPLE: &'static str = "- type: http\n  id: bitcoin\n  url: https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=usd\n  every: 15m\n  title: Bitcoin\n  value: bitcoin.usd\n  prefix: \"$\"";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[super::display::TEMPLATE];
    const CSS: &'static str = super::display::CSS;

    type Config = HttpConfig;
    type Data = Shown;

    fn new(cfg: HttpConfig, _core: &Config) -> anyhow::Result<Self> {
        let url = expand_env(&cfg.url)?;
        anyhow::ensure!(
            url.starts_with("https://") || url.starts_with("http://"),
            "url must start with https:// or http://"
        );
        let headers = cfg
            .headers
            .iter()
            .map(|(k, v)| Ok((k.clone(), expand_env(v)?)))
            .collect::<anyhow::Result<_>>()?;
        let every = super::display::parse_every(&cfg.every)?.max(30);
        Ok(Self {
            cfg,
            url,
            headers,
            every,
        })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.every)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<Shown> {
        let mut req = ctx.http.get(&self.url).header("Accept", "application/json");
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }
        // Errors never include the URL: it may contain an API key.
        let resp = req.send().await.map_err(|e| e.without_url())?;
        let resp = resp.error_for_status().map_err(|e| e.without_url())?;
        let text = resp.text().await.map_err(|e| e.without_url())?;
        // Plain-text endpoints work too: shown as text.
        let doc =
            serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.trim().to_string()));
        self.cfg.display().show(&doc)
    }

    fn demo(&self, _now: DateTime<Tz>) -> Option<Shown> {
        let sample = serde_json::json!({"value": 87412.6, "items": [{"title": "First sample item"}, {"title": "Second sample item"}]});
        let mut d = self.cfg.display();
        if d.value.is_some() || d.items.is_some() {
            // Paths point into the real API's shape; show something generic instead.
            d.value = d.value.map(|_| "value".into());
            d.items = d.items.map(|_| "items".into());
            d.item_title = None;
            d.item_detail = None;
        }
        d.show(&sample).ok()
    }

    fn panels(&self, shown: &Shown, _ctx: &RenderCtx) -> Vec<Panel> {
        vec![self.cfg.display().panel(shown)]
    }
}
