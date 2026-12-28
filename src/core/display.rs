//! What kind of screen the page is drawn for: black-and-white e-ink,
//! colour e-ink (Kaleido), or an ordinary colour screen (LCD/OLED), and a
//! light or dark theme.
//!
//! The config sets the default:
//!
//! ```yaml
//! display:
//!   screen: color        # eink (default) | color-eink | color
//!   theme: auto          # light | dark | auto (dark at night; colour screens only)
//!   dark_from: "21:00"   # for theme: auto
//!   dark_until: "07:00"
//! ```
//!
//! A screen can choose for itself with `?screen=color&theme=dark` in its
//! address, so one server can drive an e-ink tablet and a colour monitor.
//! The Android app passes a guess (`?screen_hint=`) from the device's
//! brand and model, used only when neither the address nor the config says.

use chrono::{NaiveTime, Timelike};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Screen {
    /// Black and white e-ink (Boox, reMarkable browser, Kindle…): no colour,
    /// redraw only when something changes.
    #[default]
    Eink,
    /// Colour e-ink (Kaleido: Boox "C" models, PocketBook Color…): black
    /// text with a few strong colours for calendars and markers.
    ColorEink,
    /// An LCD or OLED screen: full colour, light or dark theme.
    Color,
}

impl Screen {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "eink" | "e-ink" | "mono" | "bw" => Some(Self::Eink),
            "color-eink" | "colour-eink" | "kaleido" => Some(Self::ColorEink),
            "color" | "colour" | "lcd" | "oled" => Some(Self::Color),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eink => "eink",
            Self::ColorEink => "color-eink",
            Self::Color => "color",
        }
    }

    pub fn is_eink(self) -> bool {
        self != Self::Color
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    /// Dark between `dark_from` and `dark_until` (colour screens only).
    Auto,
}

impl Theme {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

fn default_dark_from() -> String {
    "21:00".into()
}
fn default_dark_until() -> String {
    "07:00".into()
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct DisplayConfig {
    /// Unset: decided by the screen (Android app guess), else e-ink.
    pub screen: Option<Screen>,
    pub theme: Theme,
    #[serde(default = "default_dark_from")]
    pub dark_from: String,
    #[serde(default = "default_dark_until")]
    pub dark_until: String,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            screen: None,
            theme: Theme::Light,
            dark_from: default_dark_from(),
            dark_until: default_dark_until(),
        }
    }
}

fn parse_hm(s: &str) -> anyhow::Result<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| anyhow::anyhow!("display: {s:?} isn't a time like 21:00"))
}

impl DisplayConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        parse_hm(&self.dark_from)?;
        parse_hm(&self.dark_until)?;
        Ok(())
    }

    /// Is `t` inside the dark hours (which may wrap past midnight)?
    fn is_dark_at(&self, t: NaiveTime) -> bool {
        let (Ok(from), Ok(until)) = (parse_hm(&self.dark_from), parse_hm(&self.dark_until)) else {
            return false;
        };
        if from <= until {
            t >= from && t < until
        } else {
            t >= from || t < until
        }
    }

    /// Minutes after midnight when the theme next flips, if it can.
    pub fn next_flip(&self, t: NaiveTime) -> Option<NaiveTime> {
        let (from, until) = (
            parse_hm(&self.dark_from).ok()?,
            parse_hm(&self.dark_until).ok()?,
        );
        Some(if self.is_dark_at(t) { until } else { from })
    }
}

/// What one page is drawn for.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Look {
    pub screen: Screen,
    /// "light" or "dark", after resolving `auto`.
    pub dark: bool,
    /// The theme follows the clock, so the page must redraw at `next_flip`.
    pub auto_theme: bool,
}

/// Per-request choices, from the page's address.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub screen: Option<String>,
    pub screen_hint: Option<String>,
    pub theme: Option<String>,
}

impl Request {
    pub fn from_query(q: &std::collections::HashMap<String, String>) -> Self {
        Self {
            screen: q.get("screen").cloned(),
            screen_hint: q.get("screen_hint").cloned(),
            theme: q.get("theme").cloned(),
        }
    }
}

/// Resolve the look: the address beats the config, which beats the device's
/// own guess; e-ink otherwise. E-ink is always light: dark e-ink ghosts.
pub fn resolve(cfg: &DisplayConfig, req: &Request, local_time: NaiveTime) -> Look {
    let screen = req
        .screen
        .as_deref()
        .and_then(Screen::parse)
        .or(cfg.screen)
        .or_else(|| req.screen_hint.as_deref().and_then(Screen::parse))
        .unwrap_or_default();
    let theme = req
        .theme
        .as_deref()
        .and_then(Theme::parse)
        .unwrap_or(cfg.theme);
    let (dark, auto_theme) = match (screen, theme) {
        (Screen::Color, Theme::Dark) => (true, false),
        (Screen::Color, Theme::Auto) => (
            cfg.is_dark_at(local_time.with_second(0).unwrap_or(local_time)),
            true,
        ),
        _ => (false, false),
    };
    Look {
        screen,
        dark,
        auto_theme,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveTime {
        NaiveTime::parse_from_str(s, "%H:%M").unwrap()
    }

    fn req(screen: Option<&str>, hint: Option<&str>, theme: Option<&str>) -> Request {
        Request {
            screen: screen.map(Into::into),
            screen_hint: hint.map(Into::into),
            theme: theme.map(Into::into),
        }
    }

    #[test]
    fn precedence_address_then_config_then_hint() {
        let mut cfg = DisplayConfig::default();
        assert_eq!(
            resolve(&cfg, &req(None, None, None), t("12:00")).screen,
            Screen::Eink
        );
        assert_eq!(
            resolve(&cfg, &req(None, Some("color"), None), t("12:00")).screen,
            Screen::Color
        );
        cfg.screen = Some(Screen::ColorEink);
        assert_eq!(
            resolve(&cfg, &req(None, Some("color"), None), t("12:00")).screen,
            Screen::ColorEink
        );
        assert_eq!(
            resolve(&cfg, &req(Some("colour"), Some("eink"), None), t("12:00")).screen,
            Screen::Color
        );
        assert_eq!(
            resolve(&cfg, &req(Some("nonsense"), None, None), t("12:00")).screen,
            Screen::ColorEink
        );
    }

    #[test]
    fn auto_theme_wraps_midnight_and_eink_stays_light() {
        let cfg = DisplayConfig {
            screen: Some(Screen::Color),
            theme: Theme::Auto,
            ..Default::default()
        };
        assert!(resolve(&cfg, &Request::default(), t("23:30")).dark);
        assert!(resolve(&cfg, &Request::default(), t("06:59")).dark);
        assert!(!resolve(&cfg, &Request::default(), t("07:00")).dark);
        assert!(!resolve(&cfg, &Request::default(), t("20:59")).dark);
        assert_eq!(cfg.next_flip(t("12:00")), Some(t("21:00")));
        assert_eq!(cfg.next_flip(t("23:00")), Some(t("07:00")));
        let eink = DisplayConfig {
            theme: Theme::Dark,
            ..Default::default()
        };
        assert!(!resolve(&eink, &Request::default(), t("23:30")).dark);
        assert!(resolve(&eink, &req(Some("color"), None, None), t("12:00")).dark);
    }

    #[test]
    fn bad_times_are_rejected() {
        let cfg = DisplayConfig {
            dark_from: "9pm".into(),
            ..Default::default()
        };
        assert!(cfg.validate().is_err());
    }
}
