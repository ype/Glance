//! HTTP routes, access control and the settings page.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use chrono::NaiveDateTime;
use chrono_tz::Tz;
use minijinja::context;
use serde::Deserialize;

use super::app::{App, PushError, registry};
use super::{logs, time};

#[derive(Deserialize)]
struct AtQuery {
    /// Preview at a given local time, e.g. `?at=2026-11-17T10:40`.
    at: Option<String>,
    /// This screen's type and theme (see `core::display`).
    screen: Option<String>,
    screen_hint: Option<String>,
    theme: Option<String>,
}

impl AtQuery {
    /// The screen's choices: from the address, with the Android app's guess
    /// also kept in a cookie so it survives links that drop the query.
    fn look(&self, headers: &HeaderMap) -> super::display::Request {
        super::display::Request {
            screen: self.screen.clone(),
            screen_hint: self
                .screen_hint
                .clone()
                .or_else(|| cookie(headers, "glance_screen_hint")),
            theme: self.theme.clone(),
            device_screen: cookie(headers, DEVICE_SCREEN),
            device_theme: cookie(headers, DEVICE_THEME),
        }
    }
}

/// Cookies remembering "This device" choices from the Settings page.
const DEVICE_SCREEN: &str = "glance_screen";
const DEVICE_THEME: &str = "glance_theme";

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| {
            c.trim()
                .strip_prefix(name)
                .and_then(|r| r.strip_prefix('='))
                .map(str::to_string)
        })
}

fn resolve_now(app: &App, q: &AtQuery) -> chrono::DateTime<Tz> {
    let tz = app.runtime().tz;
    q.at.as_deref()
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok())
        .map(|n| time::localize(&tz, n))
        .unwrap_or_else(|| app.now())
}

const NO_STORE: (header::HeaderName, &str) = (header::CACHE_CONTROL, "no-store");

async fn index(
    State(app): State<Arc<App>>,
    Query(q): Query<AtQuery>,
    headers: HeaderMap,
) -> Response {
    match app.html_for(resolve_now(&app, &q), &q.look(&headers)) {
        Ok(html) => ([NO_STORE], Html(html)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("template error: {e:#}"),
        )
            .into_response(),
    }
}

async fn version(
    State(app): State<Arc<App>>,
    Query(q): Query<AtQuery>,
    headers: HeaderMap,
) -> Response {
    let p = app.page_for(resolve_now(&app, &q), &q.look(&headers));
    let body = serde_json::json!({ "version": p.version, "next_change": p.next_change_epoch, "now": p.now_epoch });
    ([NO_STORE], Json(body)).into_response()
}

async fn view_json(
    State(app): State<Arc<App>>,
    Query(q): Query<AtQuery>,
    headers: HeaderMap,
) -> Response {
    (
        [NO_STORE],
        Json(app.page_for(resolve_now(&app, &q), &q.look(&headers))),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Push: data sent to the dashboard (e.g. reminders from an iOS Shortcut)

async fn push(State(app): State<Arc<App>>, Path(id): Path<String>, body: Bytes) -> Response {
    match app.push(&id, &body) {
        Ok(()) => (StatusCode::OK, format!("ok: {id} updated\n")).into_response(),
        Err(PushError::NotFound) => (
            StatusCode::NOT_FOUND,
            format!("no integration with id {id:?} accepts pushed data\n"),
        )
            .into_response(),
        Err(PushError::Invalid(e)) => {
            tracing::warn!("{id}: rejected push: {e:#}");
            (StatusCode::BAD_REQUEST, format!("rejected: {e:#}\n")).into_response()
        }
    }
}

/// `GET /api/push/<id>`: what's waiting for the sender to pick up, one item
/// per line (e.g. reminders ticked on the dashboard). Empty if nothing.
async fn outbox(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.outbox(&id) {
        Some(text) => (
            [
                NO_STORE,
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            ],
            text,
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            format!("{id:?} has nothing to pick up\n"),
        )
            .into_response(),
    }
}

/// `POST /api/action/<id>/<name>`: a tap on the dashboard; the body is the argument.
async fn action(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let arg = String::from_utf8_lossy(&body);
    match app.action(&id, &name, &arg) {
        Ok(()) => (StatusCode::OK, "ok\n").into_response(),
        Err(PushError::NotFound) => {
            (StatusCode::NOT_FOUND, format!("no integration {id:?}\n")).into_response()
        }
        Err(PushError::Invalid(e)) => (StatusCode::BAD_REQUEST, format!("{e:#}\n")).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Settings

fn settings_page(
    app: &App,
    text: Option<String>,
    error: Option<String>,
    saved: bool,
    notice: Option<String>,
) -> Response {
    let rt = app.runtime();
    let text = text.unwrap_or_else(|| match app.config_path() {
        Some(p) => std::fs::read_to_string(p).unwrap_or_default(),
        None => {
            "# Running without a config file (demo). Start with --config to edit here.\n".into()
        }
    });
    let today = app.now().date_naive();
    let lan = lan_url(&rt.config.listen);
    let statuses: Vec<_> = app
        .statuses()
        .into_iter()
        .map(|s| {
            let last = s.last_ok.map(|t| {
                let t = t.with_timezone(&rt.tz);
                let hm = time::fmt_time(t, rt.config.clock_24h);
                if t.date_naive() == today { hm } else { format!("{} {hm}", t.format("%a %-d %b")) }
            });
            // The URL a phone (e.g. an iOS Shortcut) sends data to.
            let push_url = match (s.push, &lan, &rt.config.token) {
                (false, _, _) => None,
                (true, Some(u), Some(t)) => Some(format!("{u}/api/push/{}?token={t}", s.id)),
                (true, None, _) => Some("Set listen: 0.0.0.0:8080 so your phone can reach this device.".into()),
                (true, _, None) => Some("Add a token: line to the config to allow pushes from your phone.".into()),
            };
            context! { id => s.id, kind => s.kind, last_ok => last, error => s.error, push_url => push_url }
        })
        .collect();
    let integrations: Vec<_> = registry()
        .iter()
        .map(|r| context! { kind => r.kind, description => r.description, example => r.example })
        .collect();
    let remote_url = lan.clone().map(|u| match &rt.config.token {
        Some(t) => format!("{u}/settings?token={t}"),
        None => format!("{u}/"),
    });
    let ctx = context! {
        config_text => text,
        error => error,
        saved => saved,
        demo => rt.config.demo,
        statuses => statuses,
        integrations => integrations,
        recipes => minijinja::value::Serde(super::recipes::all()),
        notice => notice,
        logs => logs::lines().into_iter().rev().take(60).collect::<Vec<_>>(),
        remote_url => remote_url,
        has_token => rt.config.token.is_some(),
        active_view => crate::core::views::active(&rt.config.views, app.now()).map(|v| v.name.clone()),
        views => rt.config.views.iter().map(|v| v.name.clone()).collect::<Vec<_>>(),
        can_save => app.config_path().is_some(),
        display_screen => rt.config.display.screen.map_or("auto", |s| s.as_str()),
        display_theme => format!("{:?}", rt.config.display.theme).to_lowercase(),
    };
    match app.render_settings(ctx) {
        Ok(html) => ([NO_STORE], Html(html)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("template error: {e:#}"),
        )
            .into_response(),
    }
}

/// Settings → Screen: how this device, or every screen, draws the dashboard.
/// "This device" is remembered in cookies; "All screens" edits `display:`.
async fn screen_post(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    use super::display::{Screen, Theme, set_in_config};
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let get = |k: &str| form.get(k).map(String::as_str).unwrap_or("");
    let screen = match get("screen") {
        "auto" | "" => None,
        s => match Screen::parse(s) {
            Some(s) => Some(s),
            None => return (StatusCode::BAD_REQUEST, "unknown screen type").into_response(),
        },
    };
    let Some(theme) = Theme::parse(get("theme")) else {
        return (StatusCode::BAD_REQUEST, "unknown theme").into_response();
    };
    let theme_name = format!("{theme:?}").to_lowercase();
    if get("scope") == "device" {
        let year = 60 * 60 * 24 * 365 * 10;
        let set = |name: &str, value: Option<&str>| match value {
            Some(v) => format!("{name}={v}; Path=/; Max-Age={year}; SameSite=Lax"),
            None => format!("{name}=; Path=/; Max-Age=0; SameSite=Lax"),
        };
        let cookies = [
            (
                header::SET_COOKIE,
                set(DEVICE_SCREEN, screen.map(|s| s.as_str())),
            ),
            (
                header::SET_COOKIE,
                set(DEVICE_THEME, screen.map(|_| theme_name.as_str())),
            ),
        ];
        let note = match screen {
            Some(s) => {
                let look = match s {
                    Screen::Eink => "e-ink",
                    Screen::ColorEink => "colour e-ink",
                    Screen::Color if theme == Theme::Dark => "colour, dark",
                    Screen::Color if theme == Theme::Auto => "colour, dark at night",
                    Screen::Color => "colour",
                };
                format!("This device now shows the dashboard in {look}.")
            }
            None => "This device now follows the dashboard's setting.".into(),
        };
        let page = settings_page(&app, None, None, false, Some(note));
        return (axum::response::AppendHeaders(cookies), page).into_response();
    }
    let Some(path) = app.config_path() else {
        return settings_page(
            &app,
            None,
            Some("No config file to save to.".into()),
            false,
            None,
        );
    };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    match app.apply_config_text(&set_in_config(&text, screen, theme)) {
        Ok(()) => settings_page(&app, None, None, true, None),
        Err(e) => settings_page(&app, None, Some(format!("{e:#}")), false, None),
    }
}

#[derive(Deserialize)]
struct PictureQuery {
    width: Option<u32>,
    height: Option<u32>,
    rotate: Option<u32>,
    bits: Option<u8>,
    invert: Option<String>,
    screen: Option<String>,
    theme: Option<String>,
    at: Option<String>,
}

/// `/image.png` and `/image.bmp`: the dashboard as a picture for e-readers and
/// e-paper boards. See `core::picture`.
async fn picture(
    State(app): State<Arc<App>>,
    uri: axum::http::Uri,
    Query(q): Query<PictureQuery>,
) -> Response {
    use super::picture::{self as pic, Format, Options};
    let format = if uri.path().ends_with(".bmp") {
        Format::Bmp
    } else {
        Format::Png
    };
    let o = Options {
        width: q.width.unwrap_or(758),
        height: q.height.unwrap_or(1024),
        rotate: q.rotate.unwrap_or(0),
        bits: q.bits.unwrap_or(if format == Format::Bmp { 1 } else { 8 }),
        format,
        invert: matches!(q.invert.as_deref(), Some("1" | "true" | "yes")),
    };
    if let Err(e) = o.check() {
        return (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response();
    }
    let Some(browser) = pic::find_browser() else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            "Pictures need Chromium on the machine running Glance (e.g. `sudo apt install chromium`, \
             or set GLANCE_BROWSER to a Chrome/Chromium binary). See docs/screens.md.",
        )
            .into_response();
    };
    let at = AtQuery {
        at: q.at.clone(),
        screen: q.screen.clone(),
        screen_hint: None,
        theme: q.theme.clone(),
    };
    let now = resolve_now(&app, &at);
    // A picture is e-ink unless asked otherwise: that's what these screens are.
    let mut look = at.look(&HeaderMap::new());
    look.screen.get_or_insert_with(|| {
        if o.bits == 24 {
            "color".into()
        } else {
            "eink".into()
        }
    });
    let page = app.page_for(now, &look);
    let style = format!("{:?}{:?}", look.screen, look.theme);
    let key_version = format!("{}{style}", page.version);
    let headers = |len: usize| {
        let refresh = (page.next_change_epoch - page.now_epoch).clamp(60, 24 * 3600);
        [
            (
                header::CONTENT_TYPE,
                if format == Format::Png {
                    "image/png"
                } else {
                    "image/bmp"
                }
                .to_string(),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            // Seconds until the page next changes, so a battery device can sleep until then.
            (
                HeaderName::from_static("x-glance-next-change"),
                refresh.to_string(),
            ),
        ]
    };
    if let Some(bytes) = pic::cached(&o, &key_version, &page.time_str) {
        return (headers(bytes.len()), bytes).into_response();
    }
    let _one_at_a_time = pic::render_lock().lock().await;
    if let Some(bytes) = pic::cached(&o, &key_version, &page.time_str) {
        return (headers(bytes.len()), bytes).into_response();
    }
    let (w, h) = o.page_size();
    let mut url = format!(
        "{}/?picture=1&screen={}",
        self_url(&app),
        look.screen.as_deref().unwrap_or("eink")
    );
    if let Some(t) = &look.theme {
        url.push_str(&format!("&theme={}", urlencode(t)));
    }
    if let Some(a) = &q.at {
        url.push_str(&format!("&at={}", urlencode(a)));
    }
    let result = async {
        let shot = pic::screenshot(&browser, &url, w, h).await?;
        tokio::task::spawn_blocking(move || pic::convert(&shot, &o).map(|b| (o, b))).await?
    }
    .await;
    match result {
        Ok((o, bytes)) => {
            pic::remember(&o, &key_version, &page.time_str, bytes.clone());
            (headers(bytes.len()), bytes).into_response()
        }
        Err(e) => {
            tracing::warn!("picture failed: {e:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("couldn't draw the picture: {e:#}"),
            )
                .into_response()
        }
    }
}

/// Where this server can reach itself (requests from 127.0.0.1 need no token).
fn self_url(app: &App) -> String {
    let listen = app.runtime().config.listen.clone();
    match listen.parse::<SocketAddr>() {
        Ok(a) if a.ip().is_unspecified() => format!("http://127.0.0.1:{}", a.port()),
        Ok(a) => format!("http://{a}"),
        Err(_) => "http://127.0.0.1:8080".into(),
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn settings_get(State(app): State<Arc<App>>) -> Response {
    settings_page(&app, None, None, false, None)
}

async fn settings_post(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let text = form
        .get("config")
        .cloned()
        .unwrap_or_default()
        .replace("\r\n", "\n");
    // "Add" on a recipe: put it into the (possibly unsaved) text and show
    // the result for review. Nothing is saved until the user presses Save.
    if let Some(name) = form.get("recipe") {
        let Some(recipe) = super::recipes::get(name) else {
            return settings_page(
                &app,
                Some(text),
                Some(format!("no recipe called {name:?}")),
                false,
                None,
            );
        };
        return match super::recipes::add_to(&text, &recipe) {
            Ok(new) => {
                let note = format!(
                    "Added “{}” below (as `{}`, in the {} area). Check the settings marked in its description, then press Save.",
                    recipe.title, recipe.ids[0], recipe.place
                );
                settings_page(&app, Some(new), None, false, Some(note))
            }
            Err(e) => settings_page(&app, Some(text), Some(format!("{e:#}")), false, None),
        };
    }
    if app.config_path().is_none() {
        return settings_page(
            &app,
            Some(text),
            Some("No config file to save to.".into()),
            false,
            None,
        );
    }
    match app.apply_config_text(&text) {
        Ok(()) => settings_page(&app, None, None, true, None),
        Err(e) => settings_page(&app, Some(text), Some(format!("{e:#}")), false, None),
    }
}

// ---------------------------------------------------------------------------
// Script plugins: list, edit, check and test-run `plugins/*.rhai`.

const NEW_PLUGIN: &str = r#"// A Glance plugin. The value of the last line is shown on the dashboard:
// a number, some text, or a list of rows like #{ title: "Milk", detail: "2" }.
// Settings from the config are in `options`.

let t = now();
let part = if t.hour < 12 { "morning" } else if t.hour < 18 { "afternoon" } else { "evening" };
`Good ${part}!`
"#;

fn valid_plugin_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn plugin_names(app: &App) -> Vec<String> {
    let Some(dir) = app.plugins_dir() else {
        return vec![];
    };
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".rhai")
                .map(str::to_string)
        })
        .filter(|n| valid_plugin_name(n))
        .collect();
    v.sort();
    v
}

/// Integrations whose `file:` is this plugin, with their options.
fn plugin_users(app: &App, name: &str) -> Vec<(String, serde_yaml::Value)> {
    let rt = app.runtime();
    let want = format!("plugins/{name}.rhai");
    rt.config
        .integrations
        .iter()
        .filter(|i| i.kind == "script")
        .filter(|i| {
            i.settings
                .get("file")
                .and_then(|f| f.as_str())
                .is_some_and(|f| f.trim_start_matches("./") == want)
        })
        .map(|i| {
            (
                i.id().to_string(),
                i.settings.get("options").cloned().unwrap_or_default(),
            )
        })
        .collect()
}

fn plugin_page(
    app: &App,
    name: Option<String>,
    code: Option<String>,
    notice: Option<String>,
    error: Option<String>,
    test: Option<minijinja::Value>,
) -> Response {
    let code = code.or_else(|| {
        let n = name.as_ref()?;
        Some(
            app.plugins_dir()
                .and_then(|d| std::fs::read_to_string(d.join(format!("{n}.rhai"))).ok())
                .unwrap_or_else(|| NEW_PLUGIN.to_string()),
        )
    });
    let used_by: Vec<String> = name
        .as_deref()
        .map(|n| plugin_users(app, n).into_iter().map(|(id, _)| id).collect())
        .unwrap_or_default();
    let ctx = context! {
        dir => app.plugins_dir().is_some(),
        name => name,
        code => code,
        notice => notice,
        error => error,
        test => test,
        used_by => used_by,
        plugins => plugin_names(app),
    };
    match app.render_plugin_page(ctx) {
        Ok(html) => ([NO_STORE], Html(html)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("template error: {e:#}"),
        )
            .into_response(),
    }
}

async fn plugin_get(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let name = q
        .get("name")
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty());
    match name {
        Some(n) if !valid_plugin_name(&n) => plugin_page(
            &app,
            None,
            None,
            None,
            Some("Plugin names use lowercase letters, digits, - and _.".into()),
            None,
        ),
        n => plugin_page(&app, n, None, None, None, None),
    }
}

async fn plugin_post(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let name = form.get("name").cloned().unwrap_or_default();
    let code = form
        .get("code")
        .cloned()
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let Some(dir) = app.plugins_dir().filter(|_| valid_plugin_name(&name)) else {
        return plugin_page(
            &app,
            None,
            None,
            None,
            Some("Invalid plugin name, or no config file.".into()),
            None,
        );
    };
    let ast = match crate::integrations::script::check(&code) {
        Ok(a) => a,
        Err(e) => {
            return plugin_page(
                &app,
                Some(name),
                Some(code),
                None,
                Some(format!("{e:#}\nNot saved.")),
                None,
            );
        }
    };
    if form.get("action").map(String::as_str) == Some("test") {
        let options = plugin_users(&app, &name)
            .into_iter()
            .next()
            .map(|(_, o)| o)
            .unwrap_or_default();
        let options = match crate::integrations::script::expand(&options) {
            Ok(o) => o,
            Err(e) => {
                return plugin_page(
                    &app,
                    Some(name),
                    Some(code),
                    None,
                    Some(format!("options: {e:#}")),
                    None,
                );
            }
        };
        let rt = app.runtime();
        let host = crate::integrations::script::Host::new(
            app.http(),
            rt.tz,
            tokio::runtime::Handle::current(),
        );
        let log = host.log.clone();
        let out = tokio::task::spawn_blocking(move || {
            crate::integrations::script::run(&ast, &options, host)
        })
        .await;
        let log: Vec<String> = log.lock().map(|l| l.clone()).unwrap_or_default();
        let test = match out {
            Ok(Ok(v)) => {
                context! { result => serde_json::to_string_pretty(&v).unwrap_or_default(), log => log }
            }
            Ok(Err(e)) => context! { error => format!("{e:#}"), log => log },
            Err(e) => context! { error => format!("{e}"), log => log },
        };
        return plugin_page(&app, Some(name), Some(code), None, None, Some(test));
    }
    let path = dir.join(format!("{name}.rhai"));
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &code)) {
        return plugin_page(
            &app,
            Some(name),
            Some(code),
            None,
            Some(format!("couldn't save: {e}")),
            None,
        );
    }
    // Integrations using this file pick up the new version.
    let users = plugin_users(&app, &name);
    if !users.is_empty()
        && let Err(e) = app.reload()
    {
        return plugin_page(
            &app,
            Some(name),
            None,
            None,
            Some(format!("Saved, but the config didn't reload: {e:#}")),
            None,
        );
    }
    let note = if users.is_empty() {
        format!(
            "Saved. To show it, add an integration with type: script and file: plugins/{name}.rhai in Settings."
        )
    } else {
        "Saved. The dashboard is using the new version.".to_string()
    };
    plugin_page(&app, Some(name), None, Some(note), None, None)
}

fn same_origin(h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    origin == "null" && host.starts_with("127.0.0.1") || origin.split("://").nth(1) == Some(host)
}

/// The URL other machines on the network can use, if the server listens on all interfaces.
fn lan_url(listen: &str) -> Option<String> {
    let addr: SocketAddr = listen.parse().ok()?;
    if !addr.ip().is_unspecified() {
        return None;
    }
    // Finds the outgoing interface address without sending anything.
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    Some(format!("http://{ip}:{}", addr.port()))
}

// ---------------------------------------------------------------------------
// Access control

const COOKIE: &str = "glance_token";

/// Requests from the device itself are always allowed. Others need the
/// configured token (once via `?token=`, then a cookie). Without a token
/// configured, other machines may view the dashboard but not settings.
async fn guard(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    // Public assets: no personal data, and home-screen installs fetch them
    // without cookies on some systems.
    let public = matches!(
        req.uri().path(),
        "/manifest.json" | "/icon.svg" | "/icon.png" | "/healthz"
    );
    if is_local(peer.ip()) || public {
        return next.run(req).await;
    }
    let token = app.runtime().config.token.clone();
    let path = req.uri().path();
    let settings = path.starts_with("/settings");
    // Pushing data, fetching the outbox and tapping actions change or reveal
    // personal data: other machines always need the token for these.
    let push = path.starts_with("/api/push/") || path.starts_with("/api/action/");
    let Some(token) = token else {
        if settings {
            return (StatusCode::FORBIDDEN, "Settings can only be changed on the device itself. Set `token:` in the config to allow editing from another computer.").into_response();
        }
        if push {
            return (
                StatusCode::FORBIDDEN,
                "Pushing data from another device needs a `token:` in the dashboard's config.",
            )
                .into_response();
        }
        return next.run(req).await;
    };
    let via_query = req.uri().query().is_some_and(|q| {
        q.split('&')
            .any(|kv| kv.strip_prefix("token=") == Some(token.as_str()))
    });
    let via_cookie = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .any(|c| c.trim().strip_prefix(&format!("{COOKIE}=")) == Some(token.as_str()));
    if !via_query && !via_cookie {
        return (
            StatusCode::FORBIDDEN,
            "Forbidden: open this page with ?token=… (shown on the device's settings page).",
        )
            .into_response();
    }
    let mut resp = next.run(req).await;
    if via_query {
        let c = format!("{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict");
        if let Ok(v) = HeaderValue::from_str(&c) {
            resp.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    resp
}

fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

const ICON_SVG: &str = include_str!("../../assets/icon.svg");
const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");
const CACHE_DAY: (header::HeaderName, &str) = (header::CACHE_CONTROL, "public, max-age=86400");

/// Web app manifest. `start_url` keeps this screen's own settings (e.g.
/// `?screen=color`), passed by the page as `?start=`.
async fn manifest(Query(q): Query<HashMap<String, String>>) -> Response {
    let start = q
        .get("start")
        .filter(|s| s.starts_with("/?") || s.as_str() == "/")
        .cloned()
        .unwrap_or_else(|| "/".into());
    let body = serde_json::json!({
        "name": "Glance",
        "short_name": "Glance",
        "start_url": start,
        "display": "fullscreen",
        "background_color": "#ffffff",
        "theme_color": "#ffffff",
        "icons": [
            { "src": "/icon.svg", "sizes": "any", "type": "image/svg+xml" },
            { "src": "/icon.png", "sizes": "180x180", "type": "image/png" }
        ]
    });
    (
        [(header::CONTENT_TYPE, "application/manifest+json")],
        body.to_string(),
    )
        .into_response()
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/version", get(version))
        .route("/api/view", get(view_json))
        .route("/settings", get(settings_get).post(settings_post))
        .route("/settings/screen", post(screen_post))
        .route("/image.png", get(picture))
        .route("/image.bmp", get(picture))
        .route("/settings/plugin", get(plugin_get).post(plugin_post))
        .route(
            "/api/push/{id}",
            post(push)
                .get(outbox)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/action/{id}/{name}",
            post(action).layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route("/healthz", get(|| async { "ok" }))
        // "Add to Home Screen" on iPad / Android browsers: fullscreen, own icon.
        .route("/manifest.json", get(manifest))
        .route(
            "/icon.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml"), CACHE_DAY],
                    ICON_SVG,
                )
            }),
        )
        .route(
            "/icon.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png"), CACHE_DAY], ICON_PNG) }),
        )
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

pub async fn serve(app: Arc<App>) -> anyhow::Result<()> {
    let listen = app.runtime().config.listen.clone();
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!(
        "dashboard on http://{}{}",
        listener.local_addr()?,
        if app.runtime().config.demo {
            " (demo data)"
        } else {
            ""
        }
    );
    axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
