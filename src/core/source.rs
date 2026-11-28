//! The integration contract.
//!
//! An integration implements [`Source`]: it says how to **fetch** its data and
//! how to turn that data into **panels**. Everything else — scheduling,
//! keeping the last good data when a fetch fails, "offline" warnings, demo
//! mode, redraw-only-on-change, layout — is handled by the framework.
//!
//! See `docs/integrations.md` for a walkthrough.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::config::{Config, Units};
use super::time;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What an integration implements.
pub trait Source: Sized + Send + Sync + 'static {
    /// The `type:` used in config, e.g. `"weather"`.
    const KIND: &'static str;
    /// One-line description for the settings page.
    const DESCRIPTION: &'static str;
    /// A ready-to-paste config snippet for the settings page.
    const EXAMPLE: &'static str;
    /// Templates as `(name, source)`, usually via `include_str!`. Name them
    /// `"<kind>/<panel>.html"`.
    const TEMPLATES: &'static [(&'static str, &'static str)];
    /// Extra CSS for this integration's panels (included once per page).
    const CSS: &'static str = "";
    /// Whether the framework calls `fetch` on a schedule. Set to false for an
    /// integration that only receives pushed data.
    const PULLS: bool = true;
    /// Whether this integration accepts data pushed to
    /// `POST /api/push/<id>` (e.g. from an iOS Shortcut). See `parse_push`.
    const ACCEPTS_PUSH: bool = false;

    /// Settings from this integration's block in the config file.
    type Config: DeserializeOwned;
    /// Whatever `fetch` produces. Kept in memory between fetches.
    type Data: Send + Sync + 'static;

    fn new(config: Self::Config, core: &Config) -> anyhow::Result<Self>;

    /// How often to call `fetch`. After a failure the framework retries sooner.
    fn refresh_every(&self) -> Duration;

    /// Get fresh data. Return an error to keep showing the previous data
    /// (with an "offline" note) instead.
    fn fetch(&self, ctx: &FetchCtx) -> impl Future<Output = anyhow::Result<Self::Data>> + Send;

    /// Made-up data for `demo: true` and screenshots.
    fn demo(&self, _now: DateTime<Tz>) -> Option<Self::Data> {
        None
    }

    /// Turn data into panels. Called on every page render, so it can use the
    /// current time. Must be cheap and must not do I/O.
    fn panels(&self, data: &Self::Data, ctx: &RenderCtx) -> Vec<Panel>;

    /// Extra footer warnings derived from the data (e.g. one feed of several failed).
    fn warnings(&self, _data: &Self::Data) -> Vec<String> {
        vec![]
    }

    /// Turn a pushed request body into data (only if `ACCEPTS_PUSH`). The
    /// framework saves accepted bodies to disk and replays the last one on
    /// startup, so pushed data survives restarts. Return an error to reject
    /// the push; the sender sees the message.
    fn parse_push(&self, _body: &[u8], _received: DateTime<Utc>) -> anyhow::Result<Self::Data> {
        anyhow::bail!("{} does not accept pushed data", Self::KIND)
    }

    /// Called once after `new`, with this instance's id and where it may keep
    /// files (e.g. state that must survive a restart).
    fn attach(&mut self, _ctx: &InstanceCtx) {}

    /// Handle a tap on the dashboard: an element with
    /// `data-action="<name>" data-arg="…"` inside this integration's panel
    /// POSTs `arg` to `/api/action/<id>/<name>`, then the page redraws.
    /// Return an error to refuse it.
    fn action(&self, _name: &str, _arg: &str) -> anyhow::Result<()> {
        anyhow::bail!("{} has no actions", Self::KIND)
    }

    /// Text served at `GET /api/push/<id>`: things waiting to be picked up by
    /// whatever pushes to this integration (e.g. reminders ticked on the
    /// dashboard, for the phone to complete). `None` if not offered.
    fn outbox(&self) -> Option<String> {
        None
    }
}

/// Identity and storage of one configured integration.
pub struct InstanceCtx {
    pub id: String,
    pub base_dir: std::path::PathBuf,
}

impl InstanceCtx {
    /// A file for this instance, e.g. `file("pending")` → `<config dir>/push/<id>.pending`.
    pub fn file(&self, ext: &str) -> std::path::PathBuf {
        let safe: String = self
            .id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.base_dir.join("push").join(format!("{safe}.{ext}"))
    }
}

/// Shared things a fetch may need.
pub struct FetchCtx {
    pub http: reqwest::Client,
    pub tz: Tz,
    pub units: Units,
}

impl FetchCtx {
    /// GET a URL as text. URLs are stripped from errors because they often
    /// contain secrets (private iCal links, API keys).
    pub async fn get_text(&self, url: &str) -> anyhow::Result<String> {
        let url = url
            .strip_prefix("webcal://")
            .map(|r| format!("https://{r}"))
            .unwrap_or_else(|| url.to_string());
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| e.without_url())?;
        let resp = resp.error_for_status().map_err(|e| e.without_url())?;
        Ok(resp.text().await.map_err(|e| e.without_url())?)
    }

    pub async fn get_json<T: DeserializeOwned>(&self, url: &str) -> anyhow::Result<T> {
        Ok(serde_json::from_str(&self.get_text(url).await?)?)
    }

    pub fn now(&self) -> DateTime<Tz> {
        Utc::now().with_timezone(&self.tz)
    }
}

/// What a panel render may need.
pub struct RenderCtx {
    pub now: DateTime<Tz>,
    pub clock_24h: bool,
    pub units: Units,
    /// Names the active view hides for this integration (e.g. calendar feed
    /// or reminder list names). Use `is_hidden`.
    pub hide: Vec<String>,
    /// If not empty, the only names the active view shows for this
    /// integration; everything else counts as hidden. Use `is_hidden`.
    pub only: Vec<String>,
}

impl RenderCtx {
    /// Whether the active view hides `name` for this integration
    /// (case-insensitive): listed under `hide`, or missing from `only`.
    pub fn is_hidden(&self, name: &str) -> bool {
        let name = name.trim();
        self.hides(name)
            || (!self.only.is_empty() && !self.only.iter().any(|o| o.eq_ignore_ascii_case(name)))
    }

    /// Whether `name` is explicitly listed under the view's `hide` (ignores
    /// `only`). For optional extras, like the calendar's companion, that
    /// shouldn't vanish just because a view narrows the feeds.
    pub fn hides(&self, name: &str) -> bool {
        self.hide
            .iter()
            .any(|h| h.eq_ignore_ascii_case(name.trim()))
    }
    pub fn tz(&self) -> Tz {
        self.now.timezone()
    }
    /// "09:30" or "9:30am", per the user's clock setting.
    pub fn time(&self, t: DateTime<Tz>) -> String {
        time::fmt_time(t, self.clock_24h)
    }
    /// Local midnight starting today.
    pub fn today(&self) -> DateTime<Tz> {
        time::day_start(self.now)
    }
}

/// One rectangle on the page.
#[derive(Debug, Clone, Serialize)]
pub struct Panel {
    /// Name within the integration, e.g. `"agenda"` → addressed as `calendar.agenda`.
    pub name: &'static str,
    /// Template that renders it; receives this panel's `data` as `p`.
    pub template: &'static str,
    pub data: serde_json::Value,
    /// Redraw the page at this time even if no data changes (e.g. when the
    /// current meeting ends). The clock and countdowns tick on their own.
    #[serde(skip)]
    pub next_change: Option<DateTime<Tz>>,
    /// Take the remaining height of its column; rows marked `class="fit"`
    /// that don't fit are hidden and counted in a `data-more` element.
    pub grow: bool,
    /// Sit directly under the previous panel, without a divider.
    pub attach: bool,
    /// Scroll instead of hiding rows that don't fit (only with `grow`). The
    /// element with class `scroll-area` scrolls; without one, the whole panel.
    pub scroll: bool,
}

impl Panel {
    pub fn new(name: &'static str, template: &'static str, data: impl Serialize) -> Self {
        Self {
            name,
            template,
            data: serde_json::to_value(data).unwrap_or(serde_json::Value::Null),
            next_change: None,
            grow: false,
            attach: false,
            scroll: false,
        }
    }
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }
    pub fn attach(mut self) -> Self {
        self.attach = true;
        self
    }
    /// Make a `grow` panel scrollable; see `Panel::scroll`.
    pub fn scroll(mut self) -> Self {
        self.scroll = true;
        self
    }
    pub fn changes_at(mut self, t: Option<DateTime<Tz>>) -> Self {
        self.next_change = t;
        self
    }
}

// ---------------------------------------------------------------------------
// Framework side: type-erased instances

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub id: String,
    pub kind: &'static str,
    /// Accepts `POST /api/push/<id>`.
    pub push: bool,
    pub last_ok: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

pub struct Rendered {
    pub panels: Vec<Panel>,
    pub warnings: Vec<String>,
}

/// A configured integration, as the framework sees it.
pub trait Instance: Send + Sync {
    fn id(&self) -> &str;
    /// Whether to run `refresh` on a schedule.
    fn pulls(&self) -> bool;
    fn accepts_push(&self) -> bool;
    /// Parse and store pushed data. On error, the current data is kept.
    fn push(&self, body: &[u8], received: DateTime<Utc>) -> anyhow::Result<()>;
    /// A tap on the dashboard (see `Source::action`).
    fn action(&self, name: &str, arg: &str) -> anyhow::Result<()>;
    /// Text waiting to be picked up (see `Source::outbox`).
    fn outbox(&self) -> Option<String>;
    fn refresh_every(&self) -> Duration;
    /// Returns whether the fetch succeeded.
    fn refresh<'a>(&'a self, ctx: &'a FetchCtx) -> BoxFuture<'a, bool>;
    fn render(&self, ctx: &RenderCtx, demo: bool) -> Rendered;
    fn status(&self) -> Status;
}

struct State<D> {
    data: Option<Arc<D>>,
    last_ok: Option<DateTime<Utc>>,
    error: Option<String>,
}

struct Managed<S: Source> {
    id: String,
    source: S,
    state: RwLock<State<S::Data>>,
}

impl<S: Source> Instance for Managed<S> {
    fn id(&self) -> &str {
        &self.id
    }

    fn pulls(&self) -> bool {
        S::PULLS
    }

    fn accepts_push(&self) -> bool {
        S::ACCEPTS_PUSH
    }

    fn push(&self, body: &[u8], received: DateTime<Utc>) -> anyhow::Result<()> {
        anyhow::ensure!(S::ACCEPTS_PUSH, "{} does not accept pushed data", self.id);
        let data = self.source.parse_push(body, received)?;
        let mut st = self.state.write().unwrap_or_else(|e| e.into_inner());
        st.data = Some(Arc::new(data));
        st.last_ok = Some(received);
        st.error = None;
        Ok(())
    }

    fn action(&self, name: &str, arg: &str) -> anyhow::Result<()> {
        self.source.action(name, arg)
    }

    fn outbox(&self) -> Option<String> {
        self.source.outbox()
    }

    fn refresh_every(&self) -> Duration {
        self.source.refresh_every()
    }

    fn refresh<'a>(&'a self, ctx: &'a FetchCtx) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let result = self.source.fetch(ctx).await;
            let mut st = self.state.write().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(d) => {
                    st.data = Some(Arc::new(d));
                    st.last_ok = Some(Utc::now());
                    st.error = None;
                    tracing::debug!("{}: refreshed", self.id);
                    true
                }
                Err(e) => {
                    tracing::warn!("{}: refresh failed: {e:#}", self.id);
                    st.error = Some(format!("{e:#}"));
                    false
                }
            }
        })
    }

    fn render(&self, ctx: &RenderCtx, demo: bool) -> Rendered {
        let (data, last_ok, error) = if demo {
            (self.source.demo(ctx.now).map(Arc::new), None, None)
        } else {
            let st = self.state.read().unwrap_or_else(|e| e.into_inner());
            (st.data.clone(), st.last_ok, st.error.clone())
        };
        let mut warnings = Vec::new();
        if let Some(err) = &error {
            warnings.push(match last_ok {
                Some(t) => format!(
                    "{} offline since {}",
                    self.id,
                    ctx.time(t.with_timezone(&ctx.tz()))
                ),
                None => format!("{}: {}", self.id, short(err)),
            });
        }
        let panels = match &data {
            Some(d) => {
                warnings.extend(self.source.warnings(d));
                self.source.panels(d, ctx)
            }
            None => {
                if S::ACCEPTS_PUSH && !S::PULLS && error.is_none() {
                    warnings.push(format!(
                        "{}: waiting for first sync (see Settings)",
                        self.id
                    ));
                }
                vec![]
            }
        };
        Rendered { panels, warnings }
    }

    fn status(&self) -> Status {
        let st = self.state.read().unwrap_or_else(|e| e.into_inner());
        Status {
            id: self.id.clone(),
            kind: S::KIND,
            push: S::ACCEPTS_PUSH,
            last_ok: st.last_ok,
            error: st.error.clone(),
        }
    }
}

fn short(err: &str) -> String {
    let first = err.split(": ").next().unwrap_or(err);
    if first.chars().count() > 60 {
        format!("{}…", first.chars().take(60).collect::<String>())
    } else {
        first.to_string()
    }
}

/// An entry in the integration registry (`src/integrations/mod.rs`).
pub struct Registration {
    pub kind: &'static str,
    pub description: &'static str,
    pub example: &'static str,
    pub templates: &'static [(&'static str, &'static str)],
    pub css: &'static str,
    pub accepts_push: bool,
    pub build: fn(
        id: String,
        settings: serde_yaml::Value,
        core: &Config,
    ) -> anyhow::Result<Arc<dyn Instance>>,
}

pub const fn register<S: Source>() -> Registration {
    Registration {
        kind: S::KIND,
        description: S::DESCRIPTION,
        example: S::EXAMPLE,
        templates: S::TEMPLATES,
        css: S::CSS,
        accepts_push: S::ACCEPTS_PUSH,
        build: build::<S>,
    }
}

fn build<S: Source>(
    id: String,
    settings: serde_yaml::Value,
    core: &Config,
) -> anyhow::Result<Arc<dyn Instance>> {
    let cfg: S::Config = serde_yaml::from_value(settings)
        .map_err(|e| anyhow::anyhow!("integration {id:?} ({}): {e}", S::KIND))?;
    let mut source = S::new(cfg, core)
        .map_err(|e| anyhow::anyhow!("integration {id:?} ({}): {e:#}", S::KIND))?;
    source.attach(&InstanceCtx {
        id: id.clone(),
        base_dir: core.base_dir.clone(),
    });
    Ok(Arc::new(Managed {
        id,
        source,
        state: RwLock::new(State {
            data: None,
            last_ok: None,
            error: None,
        }),
    }))
}
