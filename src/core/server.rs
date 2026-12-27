//! HTTP routes, access control and the settings page.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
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
}

fn resolve_now(app: &App, q: &AtQuery) -> chrono::DateTime<Tz> {
    let tz = app.runtime().tz;
    q.at.as_deref()
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok())
        .map(|n| time::localize(&tz, n))
        .unwrap_or_else(|| app.now())
}

const NO_STORE: (header::HeaderName, &str) = (header::CACHE_CONTROL, "no-store");

async fn index(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Response {
    match app.html(resolve_now(&app, &q)) {
        Ok(html) => ([NO_STORE], Html(html)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("template error: {e:#}"),
        )
            .into_response(),
    }
}

async fn version(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Response {
    let p = app.page(resolve_now(&app, &q));
    let body = serde_json::json!({ "version": p.version, "next_change": p.next_change_epoch, "now": p.now_epoch });
    ([NO_STORE], Json(body)).into_response()
}

async fn view_json(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Response {
    ([NO_STORE], Json(app.page(resolve_now(&app, &q)))).into_response()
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
    if is_local(peer.ip()) {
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

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/version", get(version))
        .route("/api/view", get(view_json))
        .route("/settings", get(settings_get).post(settings_post))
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
