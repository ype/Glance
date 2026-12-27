//! Pushing data over HTTP (as the iOS Reminders Shortcut does), through the
//! real router and access control.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use glance::core::{app::App, config::Config, server, time};
use http_body_util::BodyExt;
use tower::ServiceExt;

const CONFIG: &str = "timezone: Europe/London
token: s3cret
layout:
  side: [reminders.list]
integrations:
  - type: reminders
  - type: tasks
    items: [x]
";

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dd-push-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn app_in(dir: &Path) -> std::sync::Arc<App> {
    let path = dir.join("config.yaml");
    if !path.exists() {
        std::fs::write(&path, CONFIG).unwrap();
    }
    App::new(Config::load(&path).unwrap(), Some(path)).unwrap()
}

async fn send(app: std::sync::Arc<App>, from: &str, uri: &str, body: &str) -> (StatusCode, String) {
    let peer: SocketAddr = format!("{from}:50000").parse().unwrap();
    let router = server::router(app).layer(MockConnectInfo(peer));
    let req = Request::post(uri)
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn html(app: &App) -> String {
    let now = time::localize(
        &app.runtime().tz,
        chrono::NaiveDateTime::parse_from_str("2026-11-26T08:00", "%Y-%m-%dT%H:%M").unwrap(),
    );
    app.html(now).unwrap()
}

#[tokio::test]
async fn shortcut_push_shows_reminders_and_survives_restart() {
    let dir = temp_dir("ok");
    let app = app_in(&dir);
    // Before the first sync the footer says so.
    assert!(html(&app).contains("reminders: waiting for first sync"));

    let body =
        "Call the dentist\t2026-11-26T09:00:00+00:00\tPersonal\tYes\nBuy milk\t\tGroceries\n";
    let (status, msg) = send(
        app.clone(),
        "192.168.1.50",
        "/api/push/reminders?token=s3cret",
        body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{msg}");

    let page = html(&app);
    assert!(page.contains("Call the dentist") && page.contains("Buy milk"));
    // The list scrolls, with a "↓ N more" hint for e-ink.
    assert!(page.contains("class=\"panel grow scroll\" data-panel=\"reminders.list\""));
    assert!(page.contains("scroll-area") && page.contains("data-scroll-hint"));
    assert!(!page.contains("waiting for first sync"));
    assert!(dir.join("push/reminders.body").exists());

    // A restart (new App from the same config) restores the last push.
    drop(app);
    let app = app_in(&dir);
    assert!(html(&app).contains("Call the dentist"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn push_access_control_and_validation() {
    let dir = temp_dir("guard");
    let app = app_in(&dir);
    let body = "Thing\n";

    // From another machine: token required.
    let (s, _) = send(app.clone(), "192.168.1.50", "/api/push/reminders", body).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = send(
        app.clone(),
        "192.168.1.50",
        "/api/push/reminders?token=wrong",
        body,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // From the device itself: allowed.
    let (s, _) = send(app.clone(), "127.0.0.1", "/api/push/reminders", body).await;
    assert_eq!(s, StatusCode::OK);

    // Unknown ids, and integrations that don't take pushes, are 404.
    let (s, _) = send(app.clone(), "127.0.0.1", "/api/push/nope", body).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = send(app.clone(), "127.0.0.1", "/api/push/tasks", body).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // A bad body is rejected with a reason, and the previous data is kept.
    let (s, msg) = send(
        app.clone(),
        "127.0.0.1",
        "/api/push/reminders",
        "[broken json",
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(msg.contains("invalid JSON"), "{msg}");
    assert!(html(&app).contains("Thing"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn pushes_need_a_configured_token_from_other_machines() {
    let dir = temp_dir("notoken");
    std::fs::write(
        dir.join("config.yaml"),
        CONFIG.replace("token: s3cret\n", ""),
    )
    .unwrap();
    let app = app_in(&dir);
    let (s, msg) = send(app, "192.168.1.50", "/api/push/reminders", "Thing\n").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(msg.contains("token"), "{msg}");
    std::fs::remove_dir_all(&dir).ok();
}

async fn get(app: std::sync::Arc<App>, from: &str, uri: &str) -> (StatusCode, String) {
    let peer: SocketAddr = format!("{from}:50000").parse().unwrap();
    let router = server::router(app).layer(MockConnectInfo(peer));
    let resp = router
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn tick_on_dashboard_then_phone_completes_it() {
    let dir = temp_dir("tick");
    let app = app_in(&dir);
    let phone = "192.168.1.50";
    let push_url = "/api/push/reminders?token=s3cret";
    let body = "Buy milk||Groceries|No\nShoes||Personal|No\n";
    send(app.clone(), phone, push_url, body).await;

    // Tapped on the Boox (requests from the device itself need no token).
    let (s, msg) = send(
        app.clone(),
        "127.0.0.1",
        "/api/action/reminders/toggle",
        "Buy milk",
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{msg}");
    let page = html(&app);
    assert!(
        page.contains("class=\"rm fit done\""),
        "ticked row is struck through"
    );
    assert!(page.contains("1 to sync"));

    // The Shortcut fetches what to complete; other machines need the token.
    assert_eq!(
        get(app.clone(), phone, "/api/push/reminders").await.0,
        StatusCode::FORBIDDEN
    );
    let (s, out) = get(app.clone(), phone, push_url).await;
    assert_eq!((s, out.as_str()), (StatusCode::OK, "Buy milk\n"));

    // Ticks survive a restart.
    drop(app);
    let app = app_in(&dir);
    assert_eq!(get(app.clone(), phone, push_url).await.1, "Buy milk\n");

    // The phone completed it, so its next push no longer contains it.
    send(app.clone(), phone, push_url, "Shoes||Personal|No\n").await;
    assert_eq!(get(app.clone(), phone, push_url).await.1, "");
    let page = html(&app);
    assert!(!page.contains("Buy milk") && !page.contains("to sync"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn actions_need_the_token_from_other_machines() {
    let dir = temp_dir("action-guard");
    let app = app_in(&dir);
    send(app.clone(), "127.0.0.1", "/api/push/reminders", "Thing\n").await;
    let url = "/api/action/reminders/toggle";
    assert_eq!(
        send(app.clone(), "192.168.1.50", url, "Thing").await.0,
        StatusCode::FORBIDDEN
    );
    let (s, _) = send(
        app.clone(),
        "192.168.1.50",
        &format!("{url}?token=s3cret"),
        "Thing",
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    // Integrations without actions refuse them.
    let (s, _) = send(app.clone(), "127.0.0.1", "/api/action/tasks/toggle", "x").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn weekend_view_shows_only_groceries() {
    let dir = temp_dir("only");
    std::fs::write(
        dir.join("config.yaml"),
        "timezone: Europe/London
layout:
  side: [reminders.list]
views:
  - name: Weekend
    when: [{days: [sat, sun]}]
    only:
      reminders: [groceries]   # case doesn't matter
      calendar: [Personal]
integrations:
  - type: reminders
  - type: calendar
    companion: pig
",
    )
    .unwrap();
    let app = app_in(&dir);
    let body = "Milk||Groceries|No\nEggs||Groceries|No\nEmail Bob||Work|No\nShoes||Personal|No\n";
    send(app.clone(), "127.0.0.1", "/api/push/reminders", body).await;
    app.refresh_all().await; // let the calendar load, so there's a day bar for the pig

    let render = |when: &str| {
        let tz = app.runtime().tz;
        let t = time::localize(
            &tz,
            chrono::NaiveDateTime::parse_from_str(when, "%Y-%m-%dT%H:%M").unwrap(),
        );
        app.html(t).unwrap()
    };
    let shown = |html: &str| {
        ["Milk", "Eggs", "Email Bob", "Shoes"]
            .into_iter()
            .filter(|t| html.contains(&format!("data-arg=\"{t}\"")))
            .collect::<Vec<_>>()
    };
    let fri = render("2026-11-27T10:00");
    let sat = render("2026-11-28T10:00");
    assert_eq!(shown(&fri), ["Milk", "Eggs", "Email Bob", "Shoes"]);
    assert_eq!(shown(&sat), ["Milk", "Eggs"]);
    // `only` narrows the calendar's feeds but doesn't send the pig away.
    assert!(sat.contains("nowmark pet"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn generic_push_shows_text_numbers_and_lists_safely() {
    let dir = temp_dir("generic");
    let path = dir.join("config.yaml");
    std::fs::write(
        &path,
        "timezone: Europe/London\ntoken: s3cret\nlayout:\n  hero: [note]\n  side: [steps, shopping]\nintegrations:\n  - type: push\n    id: note\n    title: Note\n  - type: push\n    id: steps\n    show: number\n  - type: push\n    id: shopping\n    show: list\n",
    )
    .unwrap();
    let app = app_in(&dir);
    for (id, body) in [
        ("note", "Bins out tonight <script>alert(1)</script>"),
        ("steps", "12345"),
        ("shopping", "Milk\nEggs\n\nBread\n"),
    ] {
        let (status, msg) = send(
            app.clone(),
            "192.168.1.50",
            &format!("/api/push/{id}?token=s3cret"),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{id}: {msg}");
    }
    let page = html(&app);
    assert!(
        page.contains("Bins out tonight &lt;script&gt;"),
        "pushed text must be escaped"
    );
    assert!(!page.contains("<script>alert"));
    assert!(page.contains("12,345"));
    assert!(page.contains("Milk") && page.contains("Eggs") && page.contains("Bread"));
    // A number integration rejects text, keeping the last good value.
    let (status, _) = send(
        app.clone(),
        "192.168.1.50",
        "/api/push/steps?token=s3cret",
        "lots",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html(&app).contains("12,345"));
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn plugins_page_checks_saves_and_reloads() {
    let dir = temp_dir("plugins");
    std::fs::create_dir_all(dir.join("plugins")).unwrap();
    std::fs::write(dir.join("plugins/greet.rhai"), "\"old\"").unwrap();
    std::fs::write(
        dir.join("config.yaml"),
        "timezone: Europe/London\nlayout:\n  hero: [greet]\nintegrations:\n  - type: script\n    id: greet\n    file: plugins/greet.rhai\n",
    )
    .unwrap();
    let app = app_in(&dir);
    let form = |name: &str, code: &str| format!("name={name}&action=save&code={}", urlencode(code));
    let post = |body: String| {
        let app = app.clone();
        async move {
            let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
            let req = Request::post("/settings/plugin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap();
            let resp = server::router(app)
                .layer(MockConnectInfo(peer))
                .oneshot(req)
                .await
                .unwrap();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            String::from_utf8_lossy(&bytes).into_owned()
        }
    };
    // A syntax error is reported and nothing is written.
    let page = post(form("greet", "let x = ;")).await;
    assert!(page.contains("script error") && page.contains("Not saved"));
    assert_eq!(
        std::fs::read_to_string(dir.join("plugins/greet.rhai")).unwrap(),
        "\"old\""
    );
    // Paths outside the plugins folder are refused.
    let page = post(form("../evil", "1")).await;
    assert!(page.contains("Invalid plugin name"));
    assert!(!dir.join("evil.rhai").exists());
    // A good save is written and the integration reloads with it.
    let page = post(form("greet", "\"new \" + (20 + 22)")).await;
    assert!(page.contains("using the new version"), "{page}");
    assert_eq!(
        std::fs::read_to_string(dir.join("plugins/greet.rhai")).unwrap(),
        "\"new \" + (20 + 22)"
    );
    assert!(app.runtime().instances.iter().any(|i| i.id() == "greet"));
    std::fs::remove_dir_all(&dir).ok();
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
