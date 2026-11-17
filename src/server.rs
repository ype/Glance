//! HTTP server + background refresh of calendars and weather.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use tokio::sync::RwLock;

use crate::config::Config;
use crate::ical::{self, Event, VEvent};
use crate::view::{self, Inputs, View, fmt_time};
use crate::weather::{self, Weather};
use crate::{demo, render, tasks};

/// Data from a remote source, plus whether the last refresh worked.
struct Source<T> {
    data: Option<T>,
    last_ok: Option<DateTime<Utc>>,
    error: Option<String>,
}

impl<T> Default for Source<T> {
    fn default() -> Self {
        Self {
            data: None,
            last_ok: None,
            error: None,
        }
    }
}

pub struct App {
    pub config: Config,
    pub tz: Tz,
    pub demo: bool,
    http: reqwest::Client,
    calendars: Vec<RwLock<Source<Vec<VEvent>>>>,
    weather: RwLock<Source<Weather>>,
}

impl App {
    pub fn new(config: Config, demo: bool) -> anyhow::Result<Arc<Self>> {
        let tz = config.tz()?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("daily-dashboard/", env!("CARGO_PKG_VERSION")))
            .timeout(StdDuration::from_secs(20))
            .build()?;
        let calendars = config.calendars.iter().map(|_| RwLock::default()).collect();
        Ok(Arc::new(Self {
            config,
            tz,
            demo,
            http,
            calendars,
            weather: RwLock::default(),
        }))
    }

    async fn fetch_text(&self, url: &str) -> anyhow::Result<String> {
        let url = url
            .strip_prefix("webcal://")
            .map(|r| format!("https://{r}"))
            .unwrap_or_else(|| url.to_string());
        // Strip the URL from errors: calendar URLs are secrets and errors get logged.
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| e.without_url())?;
        Ok(resp
            .error_for_status()
            .map_err(|e| e.without_url())?
            .text()
            .await
            .map_err(|e| e.without_url())?)
    }

    async fn refresh_calendars(&self) {
        for (cfg, slot) in self.config.calendars.iter().zip(&self.calendars) {
            let res = self
                .fetch_text(&cfg.url)
                .await
                .map(|t| ical::parse_calendar(&t));
            let mut s = slot.write().await;
            match res {
                Ok(evs) => {
                    tracing::info!("calendar {:?}: {} events", cfg.name, evs.len());
                    *s = Source {
                        data: Some(evs),
                        last_ok: Some(Utc::now()),
                        error: None,
                    };
                }
                Err(e) => {
                    // Never log the URL: it's a secret.
                    tracing::warn!("calendar {:?} refresh failed: {e:#}", cfg.name);
                    s.error = Some(format!("{e:#}"));
                }
            }
        }
    }

    async fn refresh_weather(&self) {
        let Some(loc) = &self.config.location else {
            return;
        };
        let url = weather::url(
            loc.latitude,
            loc.longitude,
            &self.config.timezone,
            self.config.units,
        );
        let res = async { weather::parse(&self.fetch_text(&url).await?, &self.tz) }.await;
        let mut s = self.weather.write().await;
        match res {
            Ok(w) => {
                *s = Source {
                    data: Some(w),
                    last_ok: Some(Utc::now()),
                    error: None,
                }
            }
            Err(e) => {
                tracing::warn!("weather refresh failed: {e:#}");
                s.error = Some(format!("{e:#}"));
            }
        }
    }

    pub async fn refresh_all(&self) {
        if !self.demo {
            tokio::join!(self.refresh_calendars(), self.refresh_weather());
        }
    }

    pub fn spawn_refreshers(self: &Arc<Self>) {
        if self.demo {
            return;
        }
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(StdDuration::from_secs(
                app.config.calendar_refresh_seconds.max(30),
            ));
            loop {
                tick.tick().await;
                app.refresh_calendars().await;
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(StdDuration::from_secs(
                app.config.weather_refresh_seconds.max(60),
            ));
            loop {
                tick.tick().await;
                app.refresh_weather().await;
            }
        });
    }

    pub async fn view(&self, now: DateTime<Tz>) -> View {
        if self.demo {
            let events = demo::events(now);
            let weather = demo::weather(now);
            let tasks = demo::tasks();
            return view::build(Inputs {
                now,
                config: &self.config,
                events: &events,
                weather: Some(&weather),
                tasks: Some(&tasks),
                warnings: vec![],
            });
        }

        let h24 = self.config.clock_24h;
        let stale = |name: &str, last_ok: Option<DateTime<Utc>>| match last_ok {
            Some(t) => format!(
                "{name} offline · last update {}",
                fmt_time(t.with_timezone(&self.tz), h24)
            ),
            None => format!("{name} unavailable"),
        };
        let mut warnings = Vec::new();

        let today = crate::ical::localize(&self.tz, now.date_naive().and_hms_opt(0, 0, 0).unwrap());
        let (win_start, win_end) = (today - Duration::days(1), today + Duration::days(3));
        let mut events: Vec<Event> = Vec::new();
        for (cfg, slot) in self.config.calendars.iter().zip(&self.calendars) {
            let s = slot.read().await;
            if let Some(v) = &s.data {
                events.extend(ical::expand(v, &cfg.name, &self.tz, win_start, win_end));
            }
            if s.error.is_some() {
                warnings.push(stale(&cfg.name, s.last_ok));
            }
        }
        let events = ical::dedupe(events);

        let w = self.weather.read().await;
        if w.error.is_some() {
            warnings.push(stale("Weather", w.last_ok));
        }

        let task_list = match &self.config.tasks {
            Some(t) => match std::fs::read_to_string(&t.file) {
                Ok(text) => Some(tasks::parse(&text)),
                Err(e) => {
                    warnings.push(format!("Tasks file unreadable: {e}"));
                    None
                }
            },
            None => None,
        };

        view::build(Inputs {
            now,
            config: &self.config,
            events: &events,
            weather: w.data.as_ref(),
            tasks: task_list.as_deref(),
            warnings,
        })
    }

    pub fn now(&self) -> DateTime<Tz> {
        Utc::now().with_timezone(&self.tz)
    }
}

#[derive(Deserialize)]
struct AtQuery {
    /// Preview the dashboard at a given local time, e.g. `?at=2026-11-17T10:40`.
    at: Option<String>,
}

fn resolve_now(app: &App, q: &AtQuery) -> DateTime<Tz> {
    q.at.as_deref()
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok())
        .map(|n| ical::localize(&app.tz, n))
        .unwrap_or_else(|| app.now())
}

async fn index(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Response {
    let view = app.view(resolve_now(&app, &q)).await;
    match render::html(&view) {
        Ok(html) => ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("template error: {e:#}"),
        )
            .into_response(),
    }
}

async fn version(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Response {
    let v = app.view(resolve_now(&app, &q)).await;
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "version": v.version, "next_change": v.next_change_epoch, "now": v.now_epoch })),
    )
        .into_response()
}

async fn view_json(State(app): State<Arc<App>>, Query(q): Query<AtQuery>) -> Json<View> {
    Json(app.view(resolve_now(&app, &q)).await)
}

pub async fn serve(app: Arc<App>) -> anyhow::Result<()> {
    app.spawn_refreshers();
    let router = Router::new()
        .route("/", get(index))
        .route("/api/version", get(version))
        .route("/api/view", get(view_json))
        .route("/healthz", get(|| async { "ok" }))
        .with_state(app.clone());
    let listener = tokio::net::TcpListener::bind(&app.config.listen).await?;
    tracing::info!(
        "dashboard on http://{}{}",
        listener.local_addr()?,
        if app.demo { " (demo data)" } else { "" }
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
