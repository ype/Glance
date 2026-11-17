use std::path::PathBuf;

use clap::{Parser, Subcommand};
use daily_dashboard::core::{app::App, config::Config, logs, server, starter, time};

/// A glanceable daily dashboard for e-ink tablets.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Path to the config file.
    #[arg(short, long, global = true, default_value = "config.yaml")]
    config: PathBuf,
    /// Use built-in sample data instead of fetching anything.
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
    /// Fetch everything once and write the page to a file.
    Render {
        #[arg(default_value = "dashboard.html")]
        out: PathBuf,
        /// Pretend it is this local time, e.g. 2026-11-17T10:40
        #[arg(long)]
        at: Option<String>,
    },
    /// Write a starter config file.
    Init {
        /// IANA timezone, e.g. Europe/London
        #[arg(long, default_value = "UTC")]
        timezone: String,
    },
    /// List available integrations with example config.
    Integrations,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    logs::init();
    let cli = Cli::parse();
    let cmd = cli.cmd.unwrap_or(Cmd::Serve { listen: None });

    match cmd {
        Cmd::Init { timezone } => {
            anyhow::ensure!(
                !cli.config.exists(),
                "{} already exists",
                cli.config.display()
            );
            std::fs::write(&cli.config, starter::starter_config(&timezone))?;
            println!(
                "wrote {}; edit it, then run `daily-dashboard`",
                cli.config.display()
            );
            return Ok(());
        }
        Cmd::Integrations => {
            for r in daily_dashboard::core::app::registry() {
                println!("{}: {}\n\n{}\n", r.kind, r.description, r.example);
            }
            return Ok(());
        }
        _ => {}
    }

    let (mut config, path) = if cli.config.exists() {
        (Config::load(&cli.config)?, Some(cli.config.clone()))
    } else if cli.demo {
        (
            Config::parse(
                &starter::starter_config("Europe/London"),
                std::path::Path::new("."),
            )?,
            None,
        )
    } else {
        anyhow::bail!(
            "{} not found. Create one with `daily-dashboard init`, or try `--demo`.",
            cli.config.display()
        );
    };
    config.demo |= cli.demo;

    match cmd {
        Cmd::Serve { listen } => {
            if let Some(l) = listen {
                config.listen = l;
            }
            server::serve(App::new(config, path)?).await
        }
        Cmd::Render { out, at } => {
            let app = App::new(config, path)?;
            app.refresh_all().await;
            let now = match at {
                Some(s) => time::localize(
                    &app.runtime().tz,
                    chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M")?,
                ),
                None => app.now(),
            };
            for w in &app.page(now).warnings {
                tracing::warn!("{w}");
            }
            std::fs::write(&out, app.html(now)?)?;
            println!("wrote {}", out.display());
            Ok(())
        }
        Cmd::Init { .. } | Cmd::Integrations => unreachable!(),
    }
}
