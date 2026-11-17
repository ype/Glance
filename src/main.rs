mod config;
mod demo;
mod ical;
mod render;
mod server;
mod tasks;
mod view;
mod weather;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::config::Config;

/// A glanceable daily dashboard for e-ink tablets.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Path to the config file.
    #[arg(short, long, global = true, default_value = "config.yaml")]
    config: PathBuf,
    /// Use built-in sample data instead of real calendars/weather.
    #[arg(long, global = true)]
    demo: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the web server (default).
    Serve {
        /// Override the listen address, e.g. 0.0.0.0:8080
        #[arg(long)]
        listen: Option<String>,
    },
    /// Fetch everything once and write the page to a file (useful for testing).
    Render {
        /// Output HTML file.
        #[arg(default_value = "dashboard.html")]
        out: PathBuf,
        /// Pretend it is this local time, e.g. 2026-11-17T10:40
        #[arg(long)]
        at: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,daily_dashboard=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let mut config = if cli.demo && !cli.config.exists() {
        Config {
            timezone: "Europe/London".into(),
            ..Config::default()
        }
    } else {
        Config::load(&cli.config)?
    };
    if cli.demo && config.location.is_none() {
        config.location = Some(config::Location {
            name: "London".into(),
            latitude: 51.5,
            longitude: -0.12,
        });
    }

    match cli.cmd.unwrap_or(Cmd::Serve { listen: None }) {
        Cmd::Serve { listen } => {
            if let Some(l) = listen {
                config.listen = l;
            }
            server::serve(server::App::new(config, cli.demo)?).await
        }
        Cmd::Render { out, at } => {
            let app = server::App::new(config, cli.demo)?;
            app.refresh_all().await;
            let now = match at {
                Some(s) => ical::localize(
                    &app.tz,
                    chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M")?,
                ),
                None => app.now(),
            };
            let view = app.view(now).await;
            for w in &view.warnings {
                tracing::warn!("{w}");
            }
            std::fs::write(&out, render::html(&view)?)?;
            println!("wrote {}", out.display());
            Ok(())
        }
    }
}
