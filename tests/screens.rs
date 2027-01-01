//! Screen types and themes: the address, config, cookie and device guess.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode, header};
use glance::core::{app::App, config::Config, server};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn app(extra: &str) -> std::sync::Arc<App> {
    let dir = std::env::temp_dir().join(format!(
        "glance-screens-{}-{}",
        std::process::id(),
        extra.len()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    let cfg = format!(
        "demo: true\ntimezone: Europe/London\n{extra}\nintegrations:\n  - type: calendar\n    feeds:\n      - {{name: Work, url: \"https://example.invalid/w.ics\", color: purple}}\n"
    );
    std::fs::write(&path, cfg).unwrap();
    App::new(Config::load(&path).unwrap(), Some(path)).unwrap()
}

async fn get(
    app: std::sync::Arc<App>,
    from: &str,
    uri: &str,
    cookie: Option<&str>,
) -> (StatusCode, String) {
    let peer: SocketAddr = format!("{from}:50000").parse().unwrap();
    let router = server::router(app).layer(MockConnectInfo(peer));
    let mut req = Request::get(uri);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    let resp = router
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn look(html: &str) -> (&str, &str) {
    let attr = |name: &str| {
        let key = format!("{name}=\"");
        let i = html.find(&key).unwrap() + key.len();
        &html[i..i + html[i..].find('"').unwrap()]
    };
    (attr("data-screen"), attr("data-theme"))
}

#[tokio::test]
async fn screen_comes_from_address_then_config_then_device() {
    let a = app("");
    let at = "at=2026-11-17T12:00";
    let (_, h) = get(a.clone(), "127.0.0.1", &format!("/?{at}"), None).await;
    assert_eq!(look(&h), ("eink", "light"));
    let (_, h) = get(
        a.clone(),
        "127.0.0.1",
        &format!("/?{at}&screen_hint=color"),
        None,
    )
    .await;
    assert_eq!(look(&h), ("color", "light"));
    // The Android app's cookie stands in when the address has no hint.
    let (_, h) = get(
        a.clone(),
        "127.0.0.1",
        &format!("/?{at}"),
        Some("glance_screen_hint=color-eink"),
    )
    .await;
    assert_eq!(look(&h), ("color-eink", "light"));
    let (_, h) = get(
        a.clone(),
        "127.0.0.1",
        &format!("/?{at}&screen=color&theme=dark"),
        None,
    )
    .await;
    assert_eq!(look(&h), ("color", "dark"));
    // Calendar colours reach the page.
    assert!(h.contains("--ev:#8e44ad"), "calendar colour missing");

    let b = app("display: {screen: color, theme: auto}");
    let (_, h) = get(
        b.clone(),
        "127.0.0.1",
        "/?at=2026-11-17T23:00&screen_hint=eink",
        None,
    )
    .await;
    assert_eq!(
        look(&h),
        ("color", "dark"),
        "config beats the device guess; auto is dark at night"
    );
    let (_, h) = get(b.clone(), "127.0.0.1", "/?at=2026-11-17T12:00", None).await;
    assert_eq!(look(&h), ("color", "light"));
    // The page redraws itself when the automatic theme flips at 21:00.
    let (_, v) = get(
        b.clone(),
        "127.0.0.1",
        "/api/version?at=2026-11-17T20:00",
        None,
    )
    .await;
    let v: serde_json::Value = serde_json::from_str(&v).unwrap();
    let flip = chrono::DateTime::parse_from_rfc3339("2026-11-17T21:00:00Z")
        .unwrap()
        .timestamp();
    assert!(v["next_change"].as_i64().unwrap() <= flip);
}

#[tokio::test]
async fn bad_display_settings_are_rejected() {
    let dir = std::env::temp_dir().join(format!("glance-screens-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for bad in ["display: {screen: plasma}", "display: {dark_from: 9pm}"] {
        let path = dir.join("config.yaml");
        std::fs::write(&path, format!("demo: true\n{bad}\n")).unwrap();
        assert!(Config::load(&path).is_err(), "{bad} should fail");
    }
    let path = dir.join("config.yaml");
    std::fs::write(&path, "demo: true\nintegrations:\n  - type: calendar\n    feeds:\n      - {name: W, url: \"https://x.invalid\", color: \"red; x\"}\n").unwrap();
    assert!(App::new(Config::load(&path).unwrap(), Some(path)).is_err());
}

#[tokio::test]
async fn home_screen_install_assets_are_public() {
    let a = app("token: secret");
    let (s, m) = get(
        a.clone(),
        "192.168.1.20",
        "/manifest.json?start=%2F%3Fscreen%3Dcolor",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let m: serde_json::Value = serde_json::from_str(&m).unwrap();
    assert_eq!(m["start_url"], "/?screen=color");
    assert_eq!(m["display"], "fullscreen");
    // Only our own pages can be the start address.
    let (_, m) = get(
        a.clone(),
        "192.168.1.20",
        "/manifest.json?start=https%3A%2F%2Fevil.example",
        None,
    )
    .await;
    assert!(m.contains("\"start_url\":\"/\""));
    assert_eq!(
        get(a.clone(), "192.168.1.20", "/icon.png", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(a.clone(), "192.168.1.20", "/icon.svg", None).await.0,
        StatusCode::OK
    );
    // The dashboard itself still needs the token.
    assert_eq!(
        get(a.clone(), "192.168.1.20", "/", None).await.0,
        StatusCode::FORBIDDEN
    );
}

async fn post_form(
    app: std::sync::Arc<App>,
    uri: &str,
    body: &str,
) -> (StatusCode, Vec<String>, String) {
    let router = server::router(app).layer(MockConnectInfo(
        "127.0.0.1:5000".parse::<SocketAddr>().unwrap(),
    ));
    let req = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let cookies = resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        cookies,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

#[tokio::test]
async fn settings_choose_screen_for_this_device_or_all() {
    let a = app("# keep me\n");
    // This device: cookies, config untouched.
    let (s, cookies, body) = post_form(
        a.clone(),
        "/settings/screen",
        "screen=color&theme=dark&scope=device",
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains("colour, dark"), "{body}");
    assert!(
        cookies
            .iter()
            .any(|c| c.starts_with("glance_screen=color;")),
        "{cookies:?}"
    );
    assert!(cookies.iter().any(|c| c.starts_with("glance_theme=dark;")));
    let (_, h) = get(
        a.clone(),
        "127.0.0.1",
        "/?at=2026-11-17T12:00",
        Some("glance_screen=color; glance_theme=dark"),
    )
    .await;
    assert_eq!(look(&h), ("color", "dark"));
    // Back to automatic clears them.
    let (_, cookies, _) = post_form(
        a.clone(),
        "/settings/screen",
        "screen=auto&theme=light&scope=device",
    )
    .await;
    assert!(cookies.iter().all(|c| c.contains("Max-Age=0")));
    // All screens: saved in the config, comments kept.
    let (s, _, body) = post_form(
        a.clone(),
        "/settings/screen",
        "screen=color-eink&theme=light&scope=all",
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains("Saved."), "{body}");
    let text = std::fs::read_to_string(a.config_path().unwrap()).unwrap();
    assert!(
        text.contains("# keep me")
            && text.contains("display:\n  screen: color-eink\n  theme: light"),
        "{text}"
    );
    let (_, h) = get(a.clone(), "127.0.0.1", "/?at=2026-11-17T12:00", None).await;
    assert_eq!(look(&h), ("color-eink", "light"));
    // Nonsense is refused.
    assert_eq!(
        post_form(
            a.clone(),
            "/settings/screen",
            "screen=plasma&theme=light&scope=all"
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}
