//! The running dashboard: configured integrations, their refresh loops, and
//! page assembly. Config can be replaced at runtime (settings page).

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Datelike, Offset, Utc};
use chrono_tz::Tz;
use minijinja::{Environment, context};
use serde::Serialize;
use tokio::task::JoinHandle;

use super::config::Config;
use super::source::{FetchCtx, Instance, InstanceCtx, Registration, RenderCtx, Status};
use super::{display, time, views};
use crate::integrations;

pub struct App {
    config_path: Option<PathBuf>,
    env: Environment<'static>,
    css: String,
    http: reqwest::Client,
    runtime: RwLock<Arc<Runtime>>,
}

pub struct Runtime {
    pub config: Arc<Config>,
    pub tz: Tz,
    pub instances: Vec<Arc<dyn Instance>>,
    /// Custom templates from the config: "<id>.<panel>" → template source.
    custom_templates: HashMap<String, String>,
    /// CSS from the config (page-wide and per integration).
    extra_css: String,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub version: String,
    pub now_epoch: i64,
    pub time_str: String,
    /// Current UTC offset of the dashboard timezone, for the client-side clock.
    pub utc_offset: i32,
    pub next_change_epoch: i64,
    pub poll_seconds: u64,
    pub clock_24h: bool,
    pub weekday: String,
    pub date: String,
    pub place: String,
    /// Name of the active view, or "".
    pub view: String,
    pub demo: bool,
    pub regions: BTreeMap<&'static str, Vec<PlacedPanel>>,
    pub warnings: Vec<String>,
    /// Changes when templates or CSS in the config change, so the screen redraws.
    pub style: String,
    /// The screen this page is drawn for, and whether it's dark.
    pub look: display::Look,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacedPanel {
    pub id: String,
    pub template: &'static str,
    pub data: serde_json::Value,
    pub grow: bool,
    pub attach: bool,
    pub scroll: bool,
    /// Uses a template from the config instead of the built-in one.
    pub custom: bool,
    /// Rendered HTML (filled in by `App::html`).
    pub html: String,
}

pub fn registry() -> &'static [Registration] {
    integrations::REGISTRY
}

impl App {
    /// Must be called inside a Tokio runtime (it starts the refresh loops).
    pub fn new(config: Config, config_path: Option<PathBuf>) -> anyhow::Result<Arc<Self>> {
        let mut env = Environment::new();
        env.add_template("page.html", include_str!("../../templates/page.html"))?;
        env.add_template(
            "settings.html",
            include_str!("../../templates/settings.html"),
        )?;
        env.add_template("macros.html", include_str!("../../templates/macros.html"))?;
        env.add_template("plugin.html", include_str!("../../templates/plugin.html"))?;
        let mut css = String::new();
        for r in registry() {
            for (name, src) in r.templates {
                env.add_template(name, src)?;
            }
            css.push_str(r.css);
        }
        let app = Arc::new(Self {
            config_path,
            env,
            css,
            http: super::http::client()?,
            runtime: RwLock::new(Arc::new(Runtime {
                config: Arc::new(Config::default()),
                tz: chrono_tz::UTC,
                instances: vec![],
                custom_templates: HashMap::new(),
                extra_css: String::new(),
                tasks: vec![],
            })),
        });
        let rt = app.build_runtime(config)?;
        app.install(rt);
        Ok(app)
    }

    pub fn runtime(&self) -> Arc<Runtime> {
        self.runtime
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn config_path(&self) -> Option<&Path> {
        self.config_path.as_deref()
    }

    fn fetch_ctx(&self, cfg: &Config, tz: Tz) -> FetchCtx {
        FetchCtx {
            http: self.http.clone(),
            tz,
            units: cfg.units,
        }
    }

    fn build_runtime(&self, config: Config) -> anyhow::Result<Runtime> {
        let tz = config.tz()?;
        let mut instances = Vec::new();
        for ic in &config.integrations {
            let reg = registry()
                .iter()
                .find(|r| r.kind == ic.kind)
                .ok_or_else(|| {
                    let known: Vec<_> = registry().iter().map(|r| r.kind).collect();
                    anyhow::anyhow!(
                        "unknown integration type {:?} (available: {})",
                        ic.kind,
                        known.join(", ")
                    )
                })?;
            instances.push((reg.build)(
                ic.id().to_string(),
                ic.settings_value(),
                &config,
            )?);
        }
        // Templates and CSS written in the config: compiled now, so a mistake
        // is reported when saving rather than as a broken panel.
        let mut custom_templates = HashMap::new();
        let mut extra_css = String::new();
        for ic in &config.integrations {
            for (panel, src) in &ic.templates {
                let name = format!("{}.{panel}", ic.id());
                self.env
                    .template_from_named_str("custom.html", src)
                    .map_err(|e| anyhow::anyhow!("template for {name}: {e}"))?;
                custom_templates.insert(name, src.clone());
            }
            if let Some(css) = &ic.css {
                extra_css.push_str(&format!("/* {} */\n{css}\n", ic.id()));
            }
        }
        if let Some(css) = &config.css {
            extra_css.push_str(&format!("/* page */\n{css}\n"));
        }
        if extra_css.contains("</") {
            anyhow::bail!("css can't contain \"</\"");
        }
        Ok(Runtime {
            custom_templates,
            extra_css,
            config: Arc::new(config),
            tz,
            instances,
            tasks: vec![],
        })
    }

    /// Start refresh loops and make `rt` current. The previous runtime's
    /// loops stop when it is dropped.
    fn install(&self, mut rt: Runtime) {
        // Restore the last pushed data, so it survives restarts and reloads.
        for inst in rt.instances.iter().filter(|i| i.accepts_push()) {
            let path = push_path(&rt.config, inst.id());
            if let Ok(body) = std::fs::read(&path) {
                let received = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .map(DateTime::<Utc>::from)
                    .unwrap_or_else(|_| Utc::now());
                if let Err(e) = inst.push(&body, received) {
                    tracing::warn!("{}: stored push data is unreadable: {e:#}", inst.id());
                }
            }
        }
        if !rt.config.demo {
            let ctx = Arc::new(self.fetch_ctx(&rt.config, rt.tz));
            for inst in rt.instances.iter().filter(|i| i.pulls()) {
                let (inst, ctx) = (inst.clone(), ctx.clone());
                rt.tasks.push(tokio::spawn(async move {
                    loop {
                        let ok = inst.refresh(&ctx).await;
                        let every = inst.refresh_every();
                        let wait = if ok {
                            every
                        } else {
                            every.min(Duration::from_secs(60))
                        };
                        tokio::time::sleep(wait.max(Duration::from_secs(5))).await;
                    }
                }));
            }
        }
        *self.runtime.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(rt);
    }

    /// Accept data pushed to `POST /api/push/<id>`: parse it, show it, and
    /// save it so it is restored after a restart.
    pub fn push(&self, id: &str, body: &[u8]) -> Result<(), PushError> {
        let rt = self.runtime();
        let inst = rt
            .instances
            .iter()
            .find(|i| i.id() == id)
            .ok_or(PushError::NotFound)?;
        if !inst.accepts_push() {
            return Err(PushError::NotFound);
        }
        inst.push(body, Utc::now()).map_err(PushError::Invalid)?;
        let path = push_path(&rt.config, id);
        let saved = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, body)?;
            std::fs::rename(&tmp, &path)
        })();
        if let Err(e) = saved {
            tracing::warn!("{id}: couldn't save pushed data: {e}");
        }
        tracing::info!("{id}: received push ({} bytes)", body.len());
        Ok(())
    }

    /// A tap on the dashboard: `POST /api/action/<id>/<name>`.
    pub fn action(&self, id: &str, name: &str, arg: &str) -> Result<(), PushError> {
        let rt = self.runtime();
        let inst = rt
            .instances
            .iter()
            .find(|i| i.id() == id)
            .ok_or(PushError::NotFound)?;
        inst.action(name, arg).map_err(PushError::Invalid)?;
        tracing::info!("{id}: action {name}");
        Ok(())
    }

    /// What's waiting to be picked up at `GET /api/push/<id>`.
    pub fn outbox(&self, id: &str) -> Option<String> {
        let rt = self.runtime();
        rt.instances.iter().find(|i| i.id() == id)?.outbox()
    }

    /// Validate, apply and save new config text (from the settings page).
    pub fn apply_config_text(&self, text: &str) -> anyhow::Result<()> {
        let base = self
            .config_path
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(Path::new("."));
        let config = Config::parse(text, base)?;
        let rt = self.build_runtime(config)?;
        if let Some(p) = &self.config_path {
            let tmp = p.with_extension("yaml.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, p)?;
        }
        self.install(rt);
        tracing::info!("configuration reloaded");
        Ok(())
    }

    /// Fetch everything once, now (used by `render`).
    pub async fn refresh_all(&self) {
        let rt = self.runtime();
        if rt.config.demo {
            return;
        }
        let ctx = self.fetch_ctx(&rt.config, rt.tz);
        for i in &rt.instances {
            i.refresh(&ctx).await;
        }
    }

    pub fn now(&self) -> DateTime<Tz> {
        Utc::now().with_timezone(&self.runtime().tz)
    }

    pub fn statuses(&self) -> Vec<Status> {
        self.runtime()
            .instances
            .iter()
            .map(|i| i.status())
            .collect()
    }

    /// Assemble the page data (no HTML yet).
    pub fn page(&self, now: DateTime<Tz>) -> Page {
        self.page_for(now, &display::Request::default())
    }

    /// The page for one screen: its address can choose the screen type and theme.
    pub fn page_for(&self, now: DateTime<Tz>, req: &display::Request) -> Page {
        let rt = self.runtime();
        let cfg = &rt.config;
        let look = display::resolve(&cfg.display, req, now.time());
        let view = views::active(&cfg.views, now);
        let layout = view.map_or_else(|| cfg.layout.clone(), |v| v.layout.apply(&cfg.layout));

        let mut by_id: HashMap<String, PlacedPanel> = HashMap::new();
        // A bare integration id in the layout means its first (main) panel.
        let mut first_panel: HashMap<String, String> = HashMap::new();
        let mut warnings = Vec::new();
        let mut next_change = time::next_day(now);
        // An automatic theme flips at fixed times: redraw then.
        if look.auto_theme
            && let Some(flip) = cfg.display.next_flip(now.time())
        {
            let mut t = time::localize(&rt.tz, now.date_naive().and_time(flip));
            if t <= now {
                t = time::localize(
                    &rt.tz,
                    (now.date_naive() + chrono::Days::new(1)).and_time(flip),
                );
            }
            if t < next_change {
                next_change = t;
            }
        }
        // Switch views on time, even if no data changes.
        if let Some(t) = views::next_change(&cfg.views, now).filter(|t| *t < next_change) {
            next_change = t;
        }
        for inst in &rt.instances {
            let ctx = RenderCtx {
                now,
                clock_24h: cfg.clock_24h,
                units: cfg.units,
                hide: view
                    .and_then(|v| v.hide.get(inst.id()))
                    .cloned()
                    .unwrap_or_default(),
                only: view
                    .and_then(|v| v.only.get(inst.id()))
                    .cloned()
                    .unwrap_or_default(),
            };
            let r = inst.render(&ctx, cfg.demo);
            warnings.extend(r.warnings);
            for p in r.panels {
                if let Some(t) = p.next_change.filter(|t| *t > now && *t < next_change) {
                    next_change = t;
                }
                let id = format!("{}.{}", inst.id(), p.name);
                first_panel
                    .entry(inst.id().to_string())
                    .or_insert_with(|| id.clone());
                let custom = rt.custom_templates.contains_key(&id);
                by_id.insert(
                    id.clone(),
                    PlacedPanel {
                        id,
                        template: p.template,
                        data: p.data,
                        grow: p.grow,
                        attach: p.attach,
                        scroll: p.scroll && p.grow,
                        custom,
                        html: String::new(),
                    },
                );
            }
        }
        let mut regions = BTreeMap::new();
        for (name, ids) in layout.regions() {
            regions.insert(
                name,
                ids.iter()
                    .filter_map(|id| {
                        let full = if id.contains('.') {
                            Some(id)
                        } else {
                            first_panel.get(id)
                        };
                        full.and_then(|f| by_id.get(f)).cloned()
                    })
                    .collect(),
            );
        }

        let mut page = Page {
            version: String::new(),
            now_epoch: now.timestamp(),
            time_str: time::fmt_time(now, cfg.clock_24h),
            utc_offset: now.offset().fix().local_minus_utc(),
            next_change_epoch: next_change.timestamp(),
            poll_seconds: cfg.poll_seconds,
            clock_24h: cfg.clock_24h,
            weekday: now.format("%A").to_string(),
            date: format!("{} {}", now.day(), now.format("%B %Y")),
            place: cfg.place.clone(),
            view: view.map(|v| v.name.clone()).unwrap_or_default(),
            demo: cfg.demo,
            regions,
            warnings,
            look,
            style: {
                let mut h = DefaultHasher::new();
                rt.extra_css.hash(&mut h);
                let mut t: Vec<_> = rt.custom_templates.iter().collect();
                t.sort();
                t.hash(&mut h);
                format!("{:016x}", h.finish())
            },
        };
        page.version = version_of(&page);
        page
    }

    pub fn html(&self, now: DateTime<Tz>) -> anyhow::Result<String> {
        self.html_for(now, &display::Request::default())
    }

    pub fn html_for(&self, now: DateTime<Tz>, req: &display::Request) -> anyhow::Result<String> {
        let rt = self.runtime();
        let mut page = self.page_for(now, req);
        for panels in page.regions.values_mut() {
            for p in panels.iter_mut() {
                p.html = self.render_panel(p, rt.custom_templates.get(&p.id).map(String::as_str));
            }
        }
        let css = format!("{}\n{}", self.css, rt.extra_css);
        Ok(self
            .env
            .get_template("page.html")?
            .render(context! { v => minijinja::value::Serde(&page), css => css })?)
    }

    fn render_panel(&self, p: &PlacedPanel, custom: Option<&str>) -> String {
        let instance = p.id.rsplit_once('.').map_or(p.id.as_str(), |(i, _)| i);
        let ctx =
            context! { p => minijinja::value::Serde(&p.data), id => &p.id, instance => instance };
        // Custom templates are named *.html so values are HTML-escaped: data
        // from an API can't inject markup or scripts into the page.
        let r = match custom {
            Some(src) => self.env.render_named_str("custom.html", src, ctx),
            None => self
                .env
                .get_template(p.template)
                .and_then(|t| t.render(ctx)),
        };
        match r {
            Ok(html) => html,
            Err(e) => {
                tracing::error!("panel {} failed to render: {e:#}", p.id);
                format!("<div class=\"empty\">{} failed to render</div>", p.id)
            }
        }
    }

    pub fn render_settings(&self, ctx: minijinja::Value) -> anyhow::Result<String> {
        Ok(self.env.get_template("settings.html")?.render(ctx)?)
    }

    pub fn render_plugin_page(&self, ctx: minijinja::Value) -> anyhow::Result<String> {
        Ok(self.env.get_template("plugin.html")?.render(ctx)?)
    }

    /// Where script plugins live: `plugins/` next to the config file.
    pub fn plugins_dir(&self) -> Option<PathBuf> {
        self.config_path()
            .and_then(|p| p.parent().map(|d| d.join("plugins")))
    }

    /// Re-apply the config file as it is on disk, e.g. after a plugin it
    /// uses has changed.
    pub fn reload(&self) -> anyhow::Result<()> {
        let path = self
            .config_path()
            .ok_or_else(|| anyhow::anyhow!("no config file"))?;
        let text = std::fs::read_to_string(path)?;
        self.apply_config_text(&text)
    }

    /// The HTTP client, for test runs of plugins.
    pub fn http(&self) -> reqwest::Client {
        self.http.clone()
    }
}

/// Hash of everything except the ticking clock: the page only reloads when this changes.
fn version_of(p: &Page) -> String {
    let mut stable = p.clone();
    stable.now_epoch = 0;
    stable.time_str.clear();
    let mut h = DefaultHasher::new();
    serde_json::to_string(&stable)
        .unwrap_or_default()
        .hash(&mut h);
    format!("{:016x}", h.finish())
}

#[derive(Debug)]
pub enum PushError {
    /// No integration with that id accepts pushes.
    NotFound,
    /// The integration rejected the body.
    Invalid(anyhow::Error),
}

/// Where the last accepted push for an integration is kept.
fn push_path(cfg: &Config, id: &str) -> PathBuf {
    InstanceCtx {
        id: id.to_string(),
        base_dir: cfg.base_dir.clone(),
    }
    .file("body")
}
