//! Core configuration (YAML). Integration-specific settings live under
//! `integrations:` and are parsed by each integration itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub timezone: String,
    pub clock_24h: bool,
    pub units: Units,
    /// Shown next to the date, e.g. your city.
    pub place: String,
    pub listen: String,
    /// How often the display asks "has anything changed?" (seconds).
    pub poll_seconds: u64,
    /// Show built-in sample data instead of fetching anything.
    pub demo: bool,
    /// If set, requests from other machines must present this token once
    /// (`?token=...`). Without it, the settings page is only reachable from
    /// the device itself.
    pub token: Option<String>,
    pub layout: Layout,
    /// Extra CSS for the whole page, e.g. to change fonts or sizes.
    pub css: Option<String>,
    /// The kind of screen (e-ink, colour e-ink, colour) and theme.
    pub display: super::display::DisplayConfig,
    pub integrations: Vec<IntegrationConfig>,
    /// Variants that switch on by day/time, e.g. a weekend view.
    pub views: Vec<super::views::View>,

    /// Directory of the config file; relative paths resolve against it.
    #[serde(skip)]
    pub base_dir: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timezone: "UTC".into(),
            clock_24h: true,
            units: Units::Metric,
            place: String::new(),
            listen: "0.0.0.0:8080".into(),
            poll_seconds: 60,
            demo: false,
            token: None,
            layout: Layout::default(),
            css: None,
            display: Default::default(),
            integrations: vec![],
            views: vec![],
            base_dir: PathBuf::from("."),
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    Metric,
    Imperial,
}

/// Where panels go. Each entry is `<integration id>.<panel>`, e.g. `calendar.agenda`.
/// Panels that aren't listed aren't shown; listed panels without data are skipped.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    /// Under the clock, top right. Keep it to one small panel.
    pub header: Vec<String>,
    /// Full width, right below the header.
    pub hero: Vec<String>,
    /// Full width, below the hero.
    pub timeline: Vec<String>,
    /// Left column; takes the remaining height.
    pub main: Vec<String>,
    /// Right column.
    pub side: Vec<String>,
    /// Full width, at the bottom.
    pub strip: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect();
        Self {
            header: v(&["weather.now"]),
            hero: v(&["calendar.focus"]),
            timeline: v(&["calendar.daybar"]),
            main: v(&["calendar.agenda"]),
            side: v(&["tasks.list", "calendar.tomorrow", "weather.tomorrow"]),
            strip: v(&["weather.hourly"]),
        }
    }
}

impl Layout {
    pub fn regions(&self) -> [(&'static str, &Vec<String>); 6] {
        [
            ("header", &self.header),
            ("hero", &self.hero),
            ("timeline", &self.timeline),
            ("main", &self.main),
            ("side", &self.side),
            ("strip", &self.strip),
        ]
    }
}

/// One entry under `integrations:`. Everything except `type` and `id` is
/// handed to the integration to parse.
#[derive(Debug, Clone, Deserialize)]
pub struct IntegrationConfig {
    #[serde(rename = "type")]
    pub kind: String,
    /// Defaults to the type. Needed when you use the same type twice.
    pub id: Option<String>,
    /// Custom templates for this integration's panels, by panel name
    /// (e.g. `main`, `agenda`). They replace the built-in look; the panel's
    /// data is available as `p` (see /api/view for what's in it).
    #[serde(default)]
    pub templates: BTreeMap<String, String>,
    /// Extra CSS added to the page for this integration.
    #[serde(default)]
    pub css: Option<String>,
    #[serde(flatten)]
    pub settings: BTreeMap<String, serde_yaml::Value>,
}

impl IntegrationConfig {
    pub fn id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.kind)
    }

    pub fn settings_value(&self) -> serde_yaml::Value {
        serde_yaml::Value::Mapping(
            self.settings
                .iter()
                .map(|(k, v)| (serde_yaml::Value::String(k.clone()), v.clone()))
                .collect(),
        )
    }
}

impl Config {
    pub fn parse(text: &str, base_dir: &Path) -> anyhow::Result<Self> {
        let mut cfg: Config = serde_yaml::from_str(text)?;
        cfg.base_dir = base_dir.to_path_buf();
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text, path.parent().unwrap_or(Path::new(".")))
            .with_context(|| format!("in {}", path.display()))
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        self.tz()?;
        self.display.validate()?;
        let mut seen = std::collections::HashSet::new();
        for i in &self.integrations {
            if !seen.insert(i.id()) {
                bail!(
                    "two integrations have the id {:?}; give one of them a different `id:`",
                    i.id()
                );
            }
        }
        let ids: Vec<&str> = self.integrations.iter().map(|i| i.id()).collect();
        let mut names = std::collections::HashSet::new();
        for v in &self.views {
            if !names.insert(v.name.to_lowercase()) {
                bail!("two views are called {:?}", v.name);
            }
            v.validate(&ids)?;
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

    pub fn resolve_path(&self, p: &Path) -> PathBuf {
        if p.is_relative() {
            self.base_dir.join(p)
        } else {
            p.to_path_buf()
        }
    }
}

/// Expands `${ENV_VAR}` references, so secrets can stay out of the file.
pub fn expand_env(s: &str) -> anyhow::Result<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let j = after.find('}').context("unterminated ${")?;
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
        let cfg = Config::parse(include_str!("../../config.example.yaml"), Path::new(".")).unwrap();
        assert!(cfg.integrations.iter().any(|i| i.kind == "calendar"));
        let cal = cfg
            .integrations
            .iter()
            .find(|i| i.kind == "calendar")
            .unwrap();
        assert!(cal.settings.contains_key("feeds"));
    }

    #[test]
    fn partial_layout_keeps_defaults() {
        let cfg = Config::parse("layout:\n  side: [bluesky.feed]\n", Path::new(".")).unwrap();
        assert_eq!(cfg.layout.side, vec!["bluesky.feed"]);
        assert_eq!(cfg.layout.main, Layout::default().main);
    }

    #[test]
    fn rejects_duplicate_ids() {
        let err = Config::parse(
            "integrations:\n  - type: tasks\n  - type: tasks\n",
            Path::new("."),
        )
        .unwrap_err();
        assert!(err.to_string().contains("two integrations"));
    }

    #[test]
    fn env_expansion() {
        // SAFETY: tests touch a variable nothing else uses.
        unsafe { std::env::set_var("DD_TEST_SECRET", "abc") };
        assert_eq!(
            expand_env("https://x/${DD_TEST_SECRET}/a.ics").unwrap(),
            "https://x/abc/a.ics"
        );
        assert!(expand_env("${DD_DEFINITELY_UNSET}").is_err());
    }
}
