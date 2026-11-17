//! JNI entry point for the Android app: starts the server on a background
//! thread and returns the URL for the WebView.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::mpsc;

use jni::EnvUnowned;
use jni::objects::{JClass, JString};

use crate::core::{app::App, config::Config, logs, server, starter};

static URL: OnceLock<String> = OnceLock::new();

/// `static native String start(String dataDir, String timezone)` in
/// `io.github.ype.dailydashboard.Native`. Returns the dashboard URL, or a
/// message starting with "error:".
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_ype_dailydashboard_Native_start<'c>(
    mut unowned_env: EnvUnowned<'c>,
    _class: JClass<'c>,
    data_dir: JString<'c>,
    timezone: JString<'c>,
) -> JString<'c> {
    let outcome = unowned_env.with_env(|env| -> Result<_, jni::errors::Error> {
        let msg = match start(&data_dir.to_string(), &timezone.to_string()) {
            Ok(url) => url,
            Err(e) => format!("error: {e:#}"),
        };
        JString::from_str(env, msg)
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

fn start(data_dir: &str, timezone: &str) -> anyhow::Result<String> {
    if let Some(url) = URL.get() {
        return Ok(url.clone()); // already running (activity recreated)
    }
    logs::init();
    let path = Path::new(data_dir).join("config.yaml");
    if !path.exists() {
        std::fs::write(&path, starter::starter_config(timezone))?;
    }
    let (tx, rx) = mpsc::channel::<anyhow::Result<String>>();
    let tz = timezone.to_string();
    std::thread::Builder::new()
        .name("dashboard".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => return drop(tx.send(Err(e.into()))),
            };
            rt.block_on(async move {
                let config = match Config::load(&path) {
                    Ok(c) => c,
                    Err(e) => {
                        // Keep the app usable so the settings page can fix the file.
                        tracing::error!("config error, starting in demo mode: {e:#}");
                        let mut c =
                            Config::parse(&starter::starter_config(&tz), path.parent().unwrap())?;
                        c.demo = true;
                        c
                    }
                };
                let port = config
                    .listen
                    .rsplit(':')
                    .next()
                    .unwrap_or("8080")
                    .to_string();
                let app = App::new(config, Some(path.clone()))?;
                let _ = tx.send(Ok(format!("http://127.0.0.1:{port}/")));
                server::serve(app).await
            })
            .unwrap_or_else(|e| tracing::error!("server stopped: {e:#}"));
        })?;
    let url = rx
        .recv()
        .map_err(|_| anyhow::anyhow!("server failed to start; see the log"))??;
    let _ = URL.set(url.clone());
    Ok(url)
}
