//! HTTP routes, access control and the settings page.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Form, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
use chrono::NaiveDateTime;
use chrono_tz::Tz;
use minijinja::context;
use serde::Deserialize;

use super::app::{App, registry};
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
// Settings

fn settings_page(app: &App, text: Option<String>, error: Option<String>, saved: bool) -> Response {
    let rt = app.runtime();
    let text = text.unwrap_or_else(|| match app.config_path() {
        Some(p) => std::fs::read_to_string(p).unwrap_or_default(),
        None => {
            "# Running without a config file (demo). Start with --config to edit here.\n".into()
        }
    });
    let statuses: Vec<_> = app
        .statuses()
        .into_iter()
        .map(|s| {
            let last = s
                .last_ok
                .map(|t| time::fmt_time(t.with_timezone(&rt.tz), rt.config.clock_24h));
            context! { id => s.id, kind => s.kind, last_ok => last, error => s.error }
        })
        .collect();
    let integrations: Vec<_> = registry()
        .iter()
        .map(|r| context! { kind => r.kind, description => r.description, example => r.example })
        .collect();
    let remote_url = lan_url(&rt.config.listen).map(|u| match &rt.config.token {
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
        logs => logs::lines().into_iter().rev().take(60).collect::<Vec<_>>(),
        remote_url => remote_url,
        has_token => rt.config.token.is_some(),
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
    settings_page(&app, None, None, false)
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
    if app.config_path().is_none() {
        return settings_page(
            &app,
            Some(text),
            Some("No config file to save to.".into()),
            false,
        );
    }
    match app.apply_config_text(&text) {
        Ok(()) => settings_page(&app, None, None, true),
        Err(e) => settings_page(&app, Some(text), Some(format!("{e:#}")), false),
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

const COOKIE: &str = "dd_token";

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
    let settings = req.uri().path().starts_with("/settings");
    let Some(token) = token else {
        if settings {
            return (StatusCode::FORBIDDEN, "Settings can only be changed on the device itself. Set `token:` in the config to allow editing from another computer.").into_response();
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
