//! Configuration, loaded from YAML (see `config.example.yaml`).
//! `config.yaml` is gitignored because private iCal URLs are secrets.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use chrono_tz::Tz;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub timezone: String,
    pub clock_24h: bool,
    pub units: Units,
    pub listen: String,
    /// How often the Boox asks "has anything changed?" (seconds).
    pub poll_seconds: u64,
    /// Visible window of the day bar; widened automatically for early/late events.
    pub day_start_hour: u32,
    pub day_end_hour: u32,
    pub location: Option<Location>,
    pub calendars: Vec<CalendarSource>,
    pub tasks: Option<TasksConfig>,
    pub calendar_refresh_seconds: u64,
    pub weather_refresh_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timezone: "UTC".into(),
            clock_24h: true,
            units: Units::Metric,
            listen: "0.0.0.0:8080".into(),
            poll_seconds: 60,
            day_start_hour: 7,
            day_end_hour: 22,
            location: None,
            calendars: vec![],
            tasks: None,
            calendar_refresh_seconds: 300,
            weather_refresh_seconds: 900,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Location {
    #[serde(default)]
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CalendarSource {
    pub name: String,
    /// `https://` or `webcal://` iCal URL. `${ENV_VAR}` references are expanded.
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TasksConfig {
    /// Markdown checklist file, relative to the config file.
    pub file: PathBuf,
    #[serde(default = "default_max_tasks")]
    pub max: usize,
}

fn default_max_tasks() -> usize {
    8
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config =
            serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        if let Some(t) = cfg.tasks.as_mut()
            && t.file.is_relative()
        {
            t.file = base.join(&t.file);
        }
        for c in &mut cfg.calendars {
            c.url = expand_env(&c.url)?;
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        self.tz()?;
        if self.day_start_hour >= self.day_end_hour || self.day_end_hour > 24 {
            bail!("day_start_hour must be < day_end_hour <= 24");
        }
        Ok(())
    }

    pub fn tz(&self) -> anyhow::Result<Tz> {
        self.timezone.parse().map_err(|_| {
            anyhow::anyhow!(
                "unknown timezone {:?} (use an IANA name like Europe/Berlin)",
                self.timezone
            )
        })
    }
}

fn expand_env(s: &str) -> anyhow::Result<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let j = after.find('}').context("unterminated ${ in calendar url")?;
        let name = &after[..j];
        out.push_str(
            &std::env::var(name)
                .with_context(|| format!("environment variable {name} is not set"))?,
        );
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let cfg: Config = serde_yaml::from_str(include_str!("../config.example.yaml")).unwrap();
        cfg.validate().unwrap();
        assert!(!cfg.calendars.is_empty());
    }

    #[test]
    fn env_expansion() {
        // SAFETY: single-threaded use of a variable no other test touches.
        unsafe { std::env::set_var("DD_TEST_SECRET", "abc") };
        assert_eq!(
            expand_env("https://x/${DD_TEST_SECRET}/basic.ics").unwrap(),
            "https://x/abc/basic.ics"
        );
        assert!(expand_env("${DD_DEFINITELY_UNSET}").is_err());
    }
}
