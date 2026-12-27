//! Script plugins: a few lines of [Rhai](https://rhai.rs) for things that
//! need logic (combining APIs, calculations, filtering), loaded at runtime.
//! No Rust, no rebuild.
//!
//! ```yaml
//! - type: script
//!   id: countdown
//!   file: plugins/countdown.rhai      # or `code: |` with the script inline
//!   options:                          # passed to the script as `options`
//!     events: { Holiday: 2027-08-01 }
//!   every: 1h
//!   title: Countdown
//! ```
//!
//! The value of the script's last line becomes the panel's data, shown like
//! `http` data: a number, a line of text, or a list (an array, or a map of
//! label → value). The `value` / `items` / … display settings and custom
//! templates work the same way.
//!
//! Scripts are sandboxed: they can't read files, touch the device, or load
//! modules. They can only call the functions registered in `engine()`, and
//! they're stopped if they run too long or use too much memory.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rhai::{AST, Array, Dynamic, Engine, EvalAltResult, Map, Scope};
use serde_json::Value;

use super::display::{Shown, with_display_fields};
use crate::core::prelude::*;

/// Most HTTP requests one run may make.
const MAX_REQUESTS: usize = 20;
/// Largest response body read, in bytes.
const MAX_BODY: usize = 2 * 1024 * 1024;
/// Longest a run may take, including requests.
const MAX_RUN: Duration = Duration::from_secs(20);

with_display_fields! {
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ScriptConfig {
        /// A `.rhai` file, relative to the config file (e.g. plugins/x.rhai).
        pub file: Option<String>,
        /// Or the script itself.
        pub code: Option<String>,
        /// Anything the script needs: passed in as `options`. `${ENV_VAR}`
        /// in string values is expanded, so keys can stay out of the config.
        #[serde(default)]
        pub options: serde_yaml::Value,
        /// How often to run it, e.g. 10m, 1h (default 15m; 1m minimum).
        #[serde(default = "default_every")]
        pub every: String,
    }
}

fn default_every() -> String {
    "15m".into()
}

pub struct Script {
    cfg: ScriptConfig,
    ast: AST,
    options: Value,
    every: u64,
    tz: Tz,
}

type Fail = Box<EvalAltResult>;

fn fail(msg: impl std::fmt::Display) -> Fail {
    msg.to_string().into()
}

/// Expand `${VAR}` in every string of a YAML value.
pub fn expand(v: &serde_yaml::Value) -> anyhow::Result<Value> {
    Ok(match v {
        serde_yaml::Value::Null => Value::Object(Default::default()),
        serde_yaml::Value::String(s) => Value::String(crate::core::config::expand_env(s)?),
        serde_yaml::Value::Sequence(xs) => {
            Value::Array(xs.iter().map(expand).collect::<anyhow::Result<_>>()?)
        }
        serde_yaml::Value::Mapping(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let k = match k {
                        serde_yaml::Value::String(s) => s.clone(),
                        other => serde_yaml::to_string(other)?.trim().to_string(),
                    };
                    Ok((k, expand(v)?))
                })
                .collect::<anyhow::Result<_>>()?,
        ),
        other => serde_json::to_value(other)?,
    })
}

/// What a running script may reach: HTTP (counted and size-limited) and
/// the configured timezone.
#[derive(Clone)]
pub struct Host {
    pub http: reqwest::Client,
    pub tz: Tz,
    pub rt: tokio::runtime::Handle,
    requests: Arc<AtomicUsize>,
    /// Set when the run is abandoned (the fetch was dropped): the script
    /// stops at its next step.
    pub cancelled: Arc<AtomicBool>,
    pub log: Arc<Mutex<Vec<String>>>,
}

impl Host {
    pub fn new(http: reqwest::Client, tz: Tz, rt: tokio::runtime::Handle) -> Self {
        Self {
            http,
            tz,
            rt,
            requests: Default::default(),
            cancelled: Default::default(),
            log: Default::default(),
        }
    }

    fn request(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: &Map,
        body: Option<String>,
    ) -> Result<String, Fail> {
        if self.requests.fetch_add(1, Ordering::SeqCst) >= MAX_REQUESTS {
            return Err(fail(format!(
                "too many requests (the limit is {MAX_REQUESTS} per run)"
            )));
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(fail("URLs must start with https:// or http://"));
        }
        let mut req = self
            .http
            .request(method, url)
            .timeout(Duration::from_secs(15));
        for (k, v) in headers {
            req = req.header(k.as_str(), v.to_string());
        }
        if let Some(b) = body {
            req = req.header("Content-Type", "application/json").body(b);
        }
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(fail("cancelled"));
        }
        // Run the request on the async runtime and wait for it here. If the
        // runtime shuts down meanwhile, the task is dropped and the wait
        // ends with an error instead of a panic.
        let (tx, rx) = std::sync::mpsc::channel();
        self.rt.spawn(async move {
            let result = async {
                // Errors never include the URL: it may contain a key.
                let mut resp = req.send().await.map_err(|e| e.without_url().to_string())?;
                let status = resp.status();
                let mut body = Vec::new();
                while let Some(chunk) = resp
                    .chunk()
                    .await
                    .map_err(|e| e.without_url().to_string())?
                {
                    body.extend_from_slice(&chunk);
                    if body.len() > MAX_BODY {
                        return Err("response too large (over 2 MB)".to_string());
                    }
                }
                if !status.is_success() {
                    return Err(format!("HTTP {status}"));
                }
                Ok(String::from_utf8_lossy(&body).into_owned())
            }
            .await;
            let _ = tx.send(result);
        });
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(r) => r.map_err(fail),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(fail("request timed out")),
            Err(_) => Err(fail("cancelled")),
        }
    }
}

fn json_to_dynamic(v: &Value) -> Result<Dynamic, Fail> {
    rhai::serde::to_dynamic(v)
}

/// "2027-08-01" or "2027-08-01T09:30" in `tz` → Unix time.
fn date_epoch(tz: Tz, s: &str) -> Result<i64, Fail> {
    let s = s.trim();
    let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
        .or_else(|_| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap_or_default())
        })
        .map_err(|_| {
            fail(format!(
                "not a date: {s:?} (use 2027-08-01 or 2027-08-01T09:30)"
            ))
        })?;
    Ok(crate::core::time::localize(&tz, naive).timestamp())
}

/// Whole days from today until a date (negative if it's passed), in `tz`.
fn days_until(tz: Tz, s: &str) -> Result<i64, Fail> {
    let target = chrono::DateTime::from_timestamp(date_epoch(tz, s)?, 0)
        .unwrap_or_default()
        .with_timezone(&tz)
        .date_naive();
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    Ok((target - today).num_days())
}

fn parse_json(s: &str) -> Result<Dynamic, Fail> {
    let v: Value = serde_json::from_str(s).map_err(|e| fail(format!("not JSON: {e}")))?;
    json_to_dynamic(&v)
}

/// A sandboxed engine with Glance's functions registered. Public so the
/// Settings page can check a script compiles.
pub fn engine(host: Option<Host>) -> Engine {
    let mut e = Engine::new();
    // No `import`: scripts can't load files or modules.
    e.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    e.disable_symbol("eval");
    e.set_max_operations(2_000_000)
        .set_max_call_levels(32)
        .set_max_expr_depths(64, 32)
        .set_max_string_size(MAX_BODY + 1024)
        .set_max_array_size(10_000)
        .set_max_map_size(10_000)
        .set_max_variables(1_000)
        .set_max_functions(200);
    let start = Instant::now();
    let cancelled = host
        .as_ref()
        .map(|h| h.cancelled.clone())
        .unwrap_or_default();
    e.on_progress(move |_| {
        if cancelled.load(Ordering::SeqCst) {
            return Some(Dynamic::from("cancelled"));
        }
        (start.elapsed() > MAX_RUN).then(|| Dynamic::from("took longer than 20 seconds"))
    });

    e.register_fn("parse_json", |s: &str| parse_json(s));
    e.register_fn("format_number", |x: f64, d: i64| {
        super::display::format_number(x, Some(d.clamp(0, 10) as usize))
    });
    e.register_fn("format_number", |x: i64, d: i64| {
        super::display::format_number(x as f64, Some(d.clamp(0, 10) as usize))
    });
    e.register_fn("format_number", |x: f64| {
        super::display::format_number(x, None)
    });
    e.register_fn("format_number", |x: i64| {
        super::display::format_number(x as f64, None)
    });
    e.register_fn("parse_feed", |xml: &str| -> Result<Array, Fail> {
        let (_, items) = super::rss::parse_feed(xml).map_err(fail)?;
        items.iter().map(rhai::serde::to_dynamic).collect()
    });

    let Some(host) = host else {
        // Checking only: register stand-ins with the same signatures.
        let none = || -> Result<Dynamic, Fail> { Err(fail("not available while checking")) };
        e.register_fn("get", move |_: &str| none());
        e.register_fn("get", move |_: &str, _: Map| none());
        e.register_fn("get_json", move |_: &str| none());
        e.register_fn("get_json", move |_: &str, _: Map| none());
        e.register_fn("post_json", move |_: &str, _: Dynamic| none());
        e.register_fn("post_json", move |_: &str, _: Dynamic, _: Map| none());
        e.register_fn("get_feed", move |_: &str| none());
        e.register_fn("now", none);
        e.register_fn("days_until", move |_: &str| none());
        e.register_fn("date_epoch", move |_: &str| none());
        e.register_fn("log", |_: &str| ());
        e.on_print(|_| ());
        return e;
    };

    let h = host.clone();
    e.register_fn("get", move |url: &str| {
        h.request(reqwest::Method::GET, url, &Map::new(), None)
    });
    let h = host.clone();
    e.register_fn("get", move |url: &str, headers: Map| {
        h.request(reqwest::Method::GET, url, &headers, None)
    });
    let h = host.clone();
    e.register_fn("get_json", move |url: &str| {
        parse_json(&h.request(reqwest::Method::GET, url, &Map::new(), None)?)
    });
    let h = host.clone();
    e.register_fn("get_json", move |url: &str, headers: Map| {
        parse_json(&h.request(reqwest::Method::GET, url, &headers, None)?)
    });
    let h = host.clone();
    e.register_fn("post_json", move |url: &str, body: Dynamic| {
        let v: Value = rhai::serde::from_dynamic(&body)?;
        parse_json(&h.request(reqwest::Method::POST, url, &Map::new(), Some(v.to_string()))?)
    });
    let h = host.clone();
    e.register_fn(
        "post_json",
        move |url: &str, body: Dynamic, headers: Map| {
            let v: Value = rhai::serde::from_dynamic(&body)?;
            parse_json(&h.request(reqwest::Method::POST, url, &headers, Some(v.to_string()))?)
        },
    );
    let h = host.clone();
    e.register_fn("get_feed", move |url: &str| -> Result<Array, Fail> {
        let xml = h.request(reqwest::Method::GET, url, &Map::new(), None)?;
        let (_, items) = super::rss::parse_feed(&xml).map_err(fail)?;
        items.iter().map(rhai::serde::to_dynamic).collect()
    });
    let tz = host.tz;
    e.register_fn("now", move || -> Result<Dynamic, Fail> {
        let t = chrono::Utc::now().with_timezone(&tz);
        json_to_dynamic(&serde_json::json!({
            "epoch": t.timestamp(),
            "year": t.format("%Y").to_string().parse::<i64>().unwrap_or(0),
            "month": t.format("%m").to_string().parse::<i64>().unwrap_or(0),
            "day": t.format("%d").to_string().parse::<i64>().unwrap_or(0),
            "hour": t.hour(),
            "minute": t.minute(),
            "weekday": t.format("%A").to_string(),
            "date": t.format("%Y-%m-%d").to_string(),
            "time": t.format("%H:%M").to_string(),
        }))
    });
    e.register_fn("days_until", move |s: &str| days_until(tz, s));
    e.register_fn("date_epoch", move |s: &str| date_epoch(tz, s));
    let log = host.log.clone();
    e.register_fn("log", move |s: &str| {
        tracing::info!("script: {s}");
        if let Ok(mut l) = log.lock() {
            l.push(s.to_string());
        }
    });
    let log = host.log.clone();
    e.on_print(move |s| {
        tracing::info!("script: {s}");
        if let Ok(mut l) = log.lock() {
            l.push(s.to_string());
        }
    });
    e
}

/// Compile a script, reporting errors with line numbers.
pub fn check(code: &str) -> anyhow::Result<AST> {
    engine(None)
        .compile(code)
        .map_err(|e| anyhow::anyhow!("script error: {e}"))
}

/// Run a compiled script and turn its result into JSON. Blocking: call it
/// from `spawn_blocking`.
pub fn run(ast: &AST, options: &Value, host: Host) -> anyhow::Result<Value> {
    let e = engine(Some(host));
    let mut scope = Scope::new();
    scope.push_constant(
        "options",
        json_to_dynamic(options).map_err(|e| anyhow::anyhow!("{e}"))?,
    );
    let out: Dynamic = e
        .eval_ast_with_scope(&mut scope, ast)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    // Unit (a script ending in a statement) means "nothing to show".
    if out.is_unit() {
        anyhow::bail!("the script's last line has no value; end it with the value to show");
    }
    rhai::serde::from_dynamic(&out)
        .map_err(|e| anyhow::anyhow!("couldn't use the script's result: {e}"))
}

impl Source for Script {
    const KIND: &'static str = "script";
    const DESCRIPTION: &'static str = "A small Rhai script for things that need logic (combine APIs, calculate, filter). Its last value is shown as a number, text or list. Sandboxed. Panel: main.";
    const EXAMPLE: &'static str = "- type: script\n  id: hello\n  title: Hello\n  code: |\n    let t = now();\n    if t.hour < 12 { \"Good morning\" } else { \"Good afternoon\" }";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[super::display::TEMPLATE];
    const CSS: &'static str = super::display::CSS;

    type Config = ScriptConfig;
    type Data = Shown;

    fn new(cfg: ScriptConfig, core: &Config) -> anyhow::Result<Self> {
        let code = match (&cfg.file, &cfg.code) {
            (Some(f), None) => {
                let path = core.resolve_path(std::path::Path::new(f));
                std::fs::read_to_string(&path)
                    .map_err(|e| anyhow::anyhow!("can't read {f}: {e}"))?
            }
            (None, Some(c)) => c.clone(),
            _ => anyhow::bail!("give either `file:` or `code:`"),
        };
        let ast = check(&code)?;
        let options = expand(&cfg.options)?;
        let every = super::display::parse_every(&cfg.every)?.max(60);
        Ok(Self {
            cfg,
            ast,
            options,
            every,
            tz: core.tz()?,
        })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.every)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<Shown> {
        let host = Host::new(ctx.http.clone(), self.tz, tokio::runtime::Handle::current());
        // If this fetch is dropped (shutdown, config reload), stop the script.
        struct CancelOnDrop(Arc<AtomicBool>);
        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _guard = CancelOnDrop(host.cancelled.clone());
        let (ast, options) = (self.ast.clone(), self.options.clone());
        let out = tokio::task::spawn_blocking(move || run(&ast, &options, host)).await??;
        self.cfg.display().show(&out)
    }

    fn demo(&self, _now: DateTime<Tz>) -> Option<Shown> {
        let mut d = self.cfg.display();
        d.value = None;
        d.items = None;
        d.show = super::display::Show::Text;
        d.show(&Value::String("Script output appears here".into()))
            .ok()
    }

    fn panels(&self, shown: &Shown, _ctx: &RenderCtx) -> Vec<Panel> {
        vec![self.cfg.display().panel(shown)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn exec(code: &str, options: Value) -> anyhow::Result<Value> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let host = Host::new(
            crate::core::http::client().unwrap(),
            chrono_tz::Europe::London,
            rt.handle().clone(),
        );
        let ast = check(code)?;
        rt.block_on(async {
            tokio::task::spawn_blocking(move || run(&ast, &options, host))
                .await
                .unwrap()
        })
    }

    #[test]
    fn results_become_json() {
        assert_eq!(exec("40 + 2", json!({})).unwrap(), json!(42));
        assert_eq!(
            exec(r#"[#{title: "a", n: 1}]"#, json!({})).unwrap(),
            json!([{"title": "a", "n": 1}])
        );
        assert_eq!(
            exec("options.name + \"!\"", json!({"name": "hi"})).unwrap(),
            json!("hi!")
        );
        assert_eq!(
            exec(r#"parse_json("{\"a\": [1, 2]}").a[1]"#, json!({})).unwrap(),
            json!(2)
        );
        assert_eq!(
            exec("format_number(1234.5, 1)", json!({})).unwrap(),
            json!("1,234.5")
        );
        assert!(
            exec("now().hour >= 0", json!({}))
                .unwrap()
                .as_bool()
                .unwrap()
        );
        assert_eq!(
            exec(r#"days_until(now().date)"#, json!({})).unwrap(),
            json!(0)
        );
        assert_eq!(
            exec(
                r#"date_epoch("2026-11-17T10:40") - date_epoch("2026-11-17")"#,
                json!({})
            )
            .unwrap(),
            json!(38400)
        );
        assert!(
            exec(r#"days_until("soon")"#, json!({}))
                .unwrap_err()
                .to_string()
                .contains("not a date")
        );
    }

    #[test]
    fn sandbox_limits() {
        let err = exec("loop { }", json!({})).unwrap_err().to_string();
        assert!(
            err.contains("many operations") || err.contains("terminated"),
            "{err}"
        );
        assert!(
            check(r#"import "os" as os; 1"#).is_ok_and(|_| exec(
                r#"import "os" as os; 1"#,
                json!({})
            )
            .is_err())
        );
        assert!(check("eval(\"1\")").is_err() || exec("eval(\"1\")", json!({})).is_err());
        let err = exec(r#"get("file:///etc/passwd")"#, json!({}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("https://"), "{err}");
        let err = exec("let x = 1;", json!({})).unwrap_err().to_string();
        assert!(err.contains("last line has no value"), "{err}");
        // `options` can't be changed by the script.
        assert!(exec("options.x = 1; 1", json!({})).is_err());
    }

    #[test]
    fn syntax_errors_have_positions() {
        let err = check("let x = ;").unwrap_err().to_string();
        assert!(err.contains("line 1"), "{err}");
    }

    #[test]
    fn options_expand_env_vars() {
        // SAFETY: tests in this module don't read this variable concurrently.
        unsafe { std::env::set_var("GLANCE_TEST_KEY", "k123") };
        let y: serde_yaml::Value =
            serde_yaml::from_str("key: ${GLANCE_TEST_KEY}\nn: 3\nlist: [a]").unwrap();
        assert_eq!(
            expand(&y).unwrap(),
            json!({"key": "k123", "n": 3, "list": ["a"]})
        );
    }
}
