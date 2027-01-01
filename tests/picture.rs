//! `/image.png` without a browser, and its option checks. (Rendering itself
//! needs Chromium; `core::picture` unit-tests the conversion.)

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use glance::core::{app::App, config::Config, server};
use http_body_util::BodyExt;
use tower::ServiceExt;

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
async fn pictures_check_options_and_explain_a_missing_browser() {
    // Only test in this binary, so changing the environment is safe.
    unsafe { std::env::set_var("GLANCE_BROWSER", "/nonexistent/chromium") };
    let dir = std::env::temp_dir().join(format!("glance-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    std::fs::write(&path, "demo: true\ntoken: secret\n").unwrap();
    let app = App::new(Config::load(&path).unwrap(), Some(path)).unwrap();

    let (s, body) = get(app.clone(), "127.0.0.1", "/image.png?width=10").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    let (s, _) = get(app.clone(), "127.0.0.1", "/image.bmp?bits=2").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, body) = get(
        app.clone(),
        "127.0.0.1",
        "/image.png?width=800&height=480&bits=1",
    )
    .await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    assert!(body.contains("Chromium"), "{body}");
    // Other machines need the token, like the page itself.
    assert_eq!(
        get(app.clone(), "192.168.1.9", "/image.png").await.0,
        StatusCode::FORBIDDEN
    );
}
