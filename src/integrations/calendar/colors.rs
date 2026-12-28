//! Calendar colours, used on colour screens (day bar blocks, agenda
//! markers, chips). E-ink ignores them.

use std::collections::HashMap;

/// Distinct, readable on light and dark backgrounds and on Kaleido e-ink.
const PALETTE: &[&str] = &[
    "#2f6fde", "#2e9e5b", "#8e44ad", "#e67e22", "#16a2a2", "#d64541", "#d4508e", "#8d6e63",
];

const NAMED: &[(&str, &str)] = &[
    ("blue", "#2f6fde"),
    ("green", "#2e9e5b"),
    ("purple", "#8e44ad"),
    ("orange", "#e67e22"),
    ("teal", "#16a2a2"),
    ("red", "#d64541"),
    ("pink", "#d4508e"),
    ("brown", "#8d6e63"),
    ("yellow", "#d4a800"),
    ("grey", "#7d8590"),
    ("gray", "#7d8590"),
    ("black", "#222222"),
];

/// `#rgb`, `#rrggbb` or a name from the list above. Strict, because it ends
/// up in a `style` attribute.
pub fn parse(s: &str) -> anyhow::Result<String> {
    let t = s.trim().to_ascii_lowercase();
    if let Some((_, hex)) = NAMED.iter().find(|(n, _)| *n == t) {
        return Ok(hex.to_string());
    }
    let ok = t.starts_with('#')
        && matches!(t.len(), 4 | 7)
        && t[1..].chars().all(|c| c.is_ascii_hexdigit());
    anyhow::ensure!(
        ok,
        "calendar colour {s:?}: use #rrggbb or one of {}",
        NAMED
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| *n != "gray")
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(t)
}

/// Colour per calendar name: the configured one, else the palette in feed
/// order. Names not in the feed list (demo data) get a stable palette entry.
#[derive(Debug, Default, Clone)]
pub struct Colors(HashMap<String, String>);

impl Colors {
    pub fn new(feeds: &[(String, Option<String>)]) -> anyhow::Result<Self> {
        let mut m = HashMap::new();
        for (i, (name, color)) in feeds.iter().enumerate() {
            let c = match color {
                Some(c) => parse(c)?,
                None => PALETTE[i % PALETTE.len()].to_string(),
            };
            m.insert(name.clone(), c);
        }
        Ok(Self(m))
    }

    pub fn get(&self, calendar: &str) -> String {
        self.0.get(calendar).cloned().unwrap_or_else(|| {
            let h = calendar
                .bytes()
                .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
            PALETTE[h % PALETTE.len()].to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_is_strict() {
        assert_eq!(parse("Green").unwrap(), "#2e9e5b");
        assert_eq!(parse("#AbC").unwrap(), "#abc");
        assert_eq!(parse("#123456").unwrap(), "#123456");
        assert!(parse("#12345g").is_err());
        assert!(parse("red; background: url(x)").is_err());
    }

    #[test]
    fn defaults_follow_feed_order() {
        let c = Colors::new(&[("Work".into(), None), ("Home".into(), Some("red".into()))]).unwrap();
        assert_eq!(c.get("Work"), PALETTE[0]);
        assert_eq!(c.get("Home"), "#d64541");
        assert_eq!(c.get("Other"), c.get("Other"));
    }
}
