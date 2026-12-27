//! Shared "show some data" layer for the no-code integrations (`http`,
//! `push`): pick values out of JSON with simple paths and show them as a
//! number, a line of text, or a list.
//!
//! Paths are dot-separated, with optional `[n]` indexes: `data.price`,
//! `items[0].name`, `results.0.title`. An empty path (or `$`) is the whole
//! document.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::source::Panel;

/// How to show the data.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// Guess from the data and the paths given.
    #[default]
    Auto,
    Number,
    Text,
    List,
}

/// The display options, shared by integrations that show arbitrary data.
#[derive(Debug, Clone, Default)]
pub struct Display {
    pub title: String,
    pub show: Show,
    pub value: Option<String>,
    pub items: Option<String>,
    pub item_title: Option<String>,
    pub item_detail: Option<String>,
    pub prefix: String,
    pub suffix: String,
    pub decimals: Option<usize>,
    pub limit: usize,
}

pub fn default_limit() -> usize {
    8
}

/// Adds the shared display fields (`title`, `show`, `value`, `items`,
/// `item_title`, `item_detail`, `prefix`, `suffix`, `decimals`, `limit`) to
/// an integration's config struct, keeping `deny_unknown_fields` working.
macro_rules! with_display_fields {
    ($(#[$m:meta])* pub struct $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        pub struct $name {
            $($body)*
            /// Heading above the panel.
            #[serde(default)]
            pub title: String,
            #[serde(default)]
            pub show: $crate::integrations::display::Show,
            /// Path to the value to show (number/text).
            pub value: Option<String>,
            /// Path to a list to show.
            pub items: Option<String>,
            /// Path, within each list item, to its title / detail.
            pub item_title: Option<String>,
            pub item_detail: Option<String>,
            #[serde(default)]
            pub prefix: String,
            #[serde(default)]
            pub suffix: String,
            pub decimals: Option<usize>,
            #[serde(default = "crate::integrations::display::default_limit")]
            pub limit: usize,
        }
        impl $name {
            pub fn display(&self) -> $crate::integrations::display::Display {
                $crate::integrations::display::Display {
                    title: self.title.clone(),
                    show: self.show,
                    value: self.value.clone(),
                    items: self.items.clone(),
                    item_title: self.item_title.clone(),
                    item_detail: self.item_detail.clone(),
                    prefix: self.prefix.clone(),
                    suffix: self.suffix.clone(),
                    decimals: self.decimals,
                    limit: self.limit.max(1),
                }
            }
        }
    };
}
pub(crate) use with_display_fields;

/// What the built-in template (and custom templates) receive as `p`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Shown {
    pub title: String,
    /// "number" | "text" | "list"
    pub kind: &'static str,
    /// The formatted value (number/text).
    pub value: String,
    pub items: Vec<Item>,
    /// List items beyond `limit`.
    pub more: usize,
    /// The whole document, for custom templates (omitted if very large).
    pub raw: Value,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Item {
    pub title: String,
    pub detail: String,
}

/// The built-in template for `Shown`.
pub const TEMPLATE: (&str, &str) = (
    "display/main.html",
    include_str!("../../templates/panels/display/main.html"),
);
pub const CSS: &str = include_str!("../../templates/panels/display/style.css");

const MAX_RAW_BYTES: usize = 64 * 1024;

/// Look up a path like `data.items[0].name`.
pub fn lookup<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.trim().trim_start_matches('$').trim_start_matches('.');
    let mut cur = root;
    if path.is_empty() {
        return Some(cur);
    }
    for part in path.split('.') {
        // "items[0][1]" → key "items", then indexes 0, 1
        let (key, rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !key.is_empty() {
            cur = match cur {
                Value::Object(m) => m.get(key)?,
                Value::Array(a) => a.get(key.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        for idx in rest.split('[').filter(|s| !s.is_empty()) {
            let n: usize = idx.trim_end_matches(']').trim().parse().ok()?;
            cur = cur.as_array()?.get(n)?;
        }
    }
    Some(cur)
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', "").parse().ok(),
        _ => None,
    }
}

/// 1234567.891 → "1,234,567.89" (with `decimals`), keeping it readable on e-ink.
pub fn format_number(x: f64, decimals: Option<usize>) -> String {
    let d = decimals.unwrap_or(if x.fract() == 0.0 || x.abs() >= 1000.0 {
        0
    } else {
        2
    });
    let s = format!("{:.*}", d, x.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |(i, f)| (i, f));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if x < 0.0 && s.chars().any(|c| c != '0' && c != '.') {
        "-"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

fn item_of(v: &Value, title: Option<&str>, detail: Option<&str>) -> Item {
    let title = match title {
        Some(p) => lookup(v, p).map(text_of).unwrap_or_default(),
        None => match v {
            Value::Object(m) => ["title", "name", "text", "label", "summary"]
                .iter()
                .find_map(|k| m.get(*k))
                .map(text_of)
                .unwrap_or_else(|| v.to_string()),
            other => text_of(other),
        },
    };
    let detail = match detail {
        Some(p) => lookup(v, p).map(text_of).unwrap_or_default(),
        // Without a path, use an obvious field if there is one.
        None => match v {
            Value::Object(m) => ["detail", "value", "subtitle"]
                .iter()
                .find_map(|k| m.get(*k))
                .map(text_of)
                .unwrap_or_default(),
            _ => String::new(),
        },
    };
    Item {
        title: clean(&title),
        detail: clean(&detail),
    }
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Display {
    /// Turn a document into what the panel shows. Errors explain a path that
    /// doesn't match, so a config mistake is easy to spot.
    pub fn show(&self, doc: &Value) -> anyhow::Result<Shown> {
        let kind = match self.show {
            Show::Auto if self.items.is_some() => Show::List,
            Show::Auto => match self
                .value
                .as_deref()
                .map(|p| lookup(doc, p))
                .unwrap_or(Some(doc))
            {
                Some(v) if number_of(v).is_some() && !v.is_string() => Show::Number,
                Some(Value::Array(_)) => Show::List,
                _ => Show::Text,
            },
            k => k,
        };
        let raw = if serde_json::to_string(doc).map_or(0, |s| s.len()) <= MAX_RAW_BYTES {
            doc.clone()
        } else {
            Value::Null
        };
        let mut shown = Shown {
            title: self.title.clone(),
            kind: "text",
            value: String::new(),
            items: vec![],
            more: 0,
            raw,
        };
        match kind {
            Show::List => {
                let path = self
                    .items
                    .as_deref()
                    .or(self.value.as_deref())
                    .unwrap_or("");
                let found = lookup(doc, path)
                    .ok_or_else(|| anyhow::anyhow!("nothing at `{path}` in the data"))?;
                let all: Vec<Item> = match found {
                    Value::Array(arr) => arr
                        .iter()
                        .map(|v| {
                            item_of(v, self.item_title.as_deref(), self.item_detail.as_deref())
                        })
                        .collect(),
                    // {"EUR": 1.19, "USD": 1.28} → one row per key.
                    Value::Object(m) => m
                        .iter()
                        .map(|(k, v)| {
                            let mut it =
                                item_of(v, self.item_title.as_deref(), self.item_detail.as_deref());
                            if self.item_title.is_none() {
                                it.title = k.clone();
                                it.detail = match (self.item_detail.as_deref(), v) {
                                    (Some(_), _) => it.detail,
                                    (None, v) if number_of(v).is_some() && !v.is_string() => {
                                        format!(
                                            "{}{}{}",
                                            self.prefix,
                                            format_number(
                                                number_of(v).unwrap_or(0.0),
                                                self.decimals
                                            ),
                                            self.suffix
                                        )
                                    }
                                    (None, Value::Object(_) | Value::Array(_)) => String::new(),
                                    (None, v) => clean(&text_of(v)),
                                };
                            }
                            it
                        })
                        .collect(),
                    _ => anyhow::bail!(
                        "`{}` isn't a list",
                        if path.is_empty() { "$" } else { path }
                    ),
                };
                shown.kind = "list";
                shown.more = all.len().saturating_sub(self.limit);
                shown.items = all.into_iter().take(self.limit).collect();
            }
            Show::Number | Show::Text | Show::Auto => {
                let path = self.value.as_deref().unwrap_or("");
                let v = lookup(doc, path)
                    .ok_or_else(|| anyhow::anyhow!("nothing at `{path}` in the data"))?;
                let body = if kind == Show::Number {
                    shown.kind = "number";
                    let n = number_of(v).ok_or_else(|| {
                        anyhow::anyhow!("`{path}` isn't a number: {}", text_of(v))
                    })?;
                    format_number(n, self.decimals)
                } else {
                    clean(&text_of(v))
                };
                shown.value = format!("{}{body}{}", self.prefix, self.suffix);
            }
        }
        Ok(shown)
    }

    pub fn panel(&self, shown: &Shown) -> Panel {
        let p = Panel::new("main", TEMPLATE.0, shown);
        if shown.kind == "list" { p.grow() } else { p }
    }
}

/// "30s", "15m", "1h", "1h30m" → seconds.
pub fn parse_every(s: &str) -> anyhow::Result<u64> {
    let mut total = 0u64;
    let mut num = String::new();
    for c in s.trim().chars() {
        match c {
            '0'..='9' => num.push(c),
            's' | 'm' | 'h' | 'd' => {
                let n: u64 = num
                    .parse()
                    .map_err(|_| anyhow::anyhow!("bad duration {s:?}"))?;
                num.clear();
                total += n * match c {
                    's' => 1,
                    'm' => 60,
                    'h' => 3600,
                    _ => 86400,
                };
            }
            ' ' => {}
            _ => anyhow::bail!("bad duration {s:?} (use e.g. 30s, 15m, 1h)"),
        }
    }
    anyhow::ensure!(
        num.is_empty() && total > 0,
        "bad duration {s:?} (use e.g. 30s, 15m, 1h)"
    );
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d() -> Display {
        Display {
            limit: 3,
            ..Default::default()
        }
    }

    #[test]
    fn paths() {
        let v = json!({"data": {"price": 42.5, "items": [{"name": "a"}, {"name": "b"}]}, "arr": [[1, 2]]});
        assert_eq!(lookup(&v, "data.price"), Some(&json!(42.5)));
        assert_eq!(lookup(&v, "data.items[1].name"), Some(&json!("b")));
        assert_eq!(lookup(&v, "data.items.0.name"), Some(&json!("a")));
        assert_eq!(lookup(&v, "arr[0][1]"), Some(&json!(2)));
        assert_eq!(lookup(&v, "$"), Some(&v));
        assert_eq!(lookup(&v, "data.nope"), None);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(format_number(1234567.891, Some(2)), "1,234,567.89");
        assert_eq!(format_number(42.0, None), "42");
        assert_eq!(format_number(12.345, None), "12.35");
        assert_eq!(format_number(87412.6, None), "87,413");
        assert_eq!(format_number(-0.5, Some(1)), "-0.5");
    }

    #[test]
    fn auto_shows_number_text_or_list() {
        let v = json!({"bitcoin": {"usd": 87412.6}, "quote": "Be kind", "news": [{"title": "One"}, {"title": "Two"}]});
        let mut x = d();
        x.value = Some("bitcoin.usd".into());
        x.prefix = "$".into();
        let s = x.show(&v).unwrap();
        assert_eq!((s.kind, s.value.as_str()), ("number", "$87,413"));

        x.value = Some("quote".into());
        x.prefix.clear();
        assert_eq!(x.show(&v).unwrap().value, "Be kind");

        let mut l = d();
        l.items = Some("news".into());
        let s = l.show(&v).unwrap();
        assert_eq!(s.kind, "list");
        assert_eq!(
            s.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
            ["One", "Two"]
        );
    }

    #[test]
    fn lists_with_paths_and_limits() {
        let v = json!([{"q": "A", "a": "x"}, {"q": "B", "a": "y"}, {"q": "C"}, {"q": "D"}]);
        let mut l = d();
        l.item_title = Some("q".into());
        l.item_detail = Some("a".into());
        let s = l.show(&v).unwrap();
        assert_eq!(
            s.items[0],
            Item {
                title: "A".into(),
                detail: "x".into()
            }
        );
        assert_eq!((s.items.len(), s.more), (3, 1));
    }

    #[test]
    fn objects_list_as_key_value_rows() {
        let v = json!({"rates": {"EUR": 1.1945, "USD": 1.2775}});
        let mut l = d();
        l.items = Some("rates".into());
        l.decimals = Some(2);
        let s = l.show(&v).unwrap();
        assert_eq!(
            s.items[0],
            Item {
                title: "EUR".into(),
                detail: "1.19".into()
            }
        );
        assert_eq!(
            s.items[1],
            Item {
                title: "USD".into(),
                detail: "1.28".into()
            }
        );
    }

    #[test]
    fn config_mistakes_are_explained() {
        let v = json!({"a": "text"});
        let mut x = d();
        x.value = Some("b".into());
        assert!(
            x.show(&v)
                .unwrap_err()
                .to_string()
                .contains("nothing at `b`")
        );
        x.value = Some("a".into());
        x.show = Show::Number;
        assert!(
            x.show(&v)
                .unwrap_err()
                .to_string()
                .contains("isn't a number")
        );
        let mut l = d();
        l.items = Some("a".into());
        assert!(l.show(&v).unwrap_err().to_string().contains("isn't a list"));
    }

    #[test]
    fn durations() {
        assert_eq!(parse_every("15m").unwrap(), 900);
        assert_eq!(parse_every("1h30m").unwrap(), 5400);
        assert!(parse_every("soon").is_err());
        assert!(parse_every("15").is_err());
    }
}
