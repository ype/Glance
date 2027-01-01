//! Ready-made config snippets ("recipes") from `examples/recipes/`, built
//! into the app so the Settings page can add one with a tap.
//!
//! A recipe file is a YAML list of integrations, preceded by three comment
//! lines: a title, a description, and `# place: <region>` saying where its
//! panel goes in the layout.

use serde::Serialize;

use super::config::{Config, Layout};

macro_rules! recipes {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../examples/recipes/", $name, ".yaml")))),*]
    };
}

/// (name, file contents). A test checks this matches the folder.
pub const FILES: &[(&str, &str)] = recipes![
    "gmail",
    "bitcoin",
    "exchange-rates",
    "stock-price",
    "quote-of-the-day",
    "dad-joke",
    "people-in-space",
    "home-assistant",
    "news-headlines",
    "hacker-news",
    "youtube-channel",
    "github-releases",
    "phone-steps",
    "message-board",
    "countdown",
    "bin-day",
    "hacker-news-points",
];

#[derive(Debug, Clone, Serialize)]
pub struct Recipe {
    pub name: &'static str,
    pub title: String,
    pub description: String,
    /// Layout region its panel goes in.
    pub place: String,
    /// The integration ids it adds.
    pub ids: Vec<String>,
    /// The YAML, without the header comments.
    pub yaml: String,
}

fn parse(name: &'static str, text: &str) -> anyhow::Result<Recipe> {
    let mut lines = text.lines();
    let mut header = |what: &str| -> anyhow::Result<String> {
        let l = lines.next().unwrap_or_default();
        l.strip_prefix("# ")
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("recipe {name}: missing {what} line"))
    };
    let title = header("title")?;
    let description = header("description")?;
    let place = header("place")?;
    let place = place
        .strip_prefix("place: ")
        .ok_or_else(|| anyhow::anyhow!("recipe {name}: third line must be `# place: <region>`"))?
        .trim()
        .to_string();
    let yaml: String = text.lines().skip(3).map(|l| format!("{l}\n")).collect();
    let items: Vec<serde_yaml::Value> =
        serde_yaml::from_str(&yaml).map_err(|e| anyhow::anyhow!("recipe {name}: {e}"))?;
    let ids = items
        .iter()
        .map(|i| {
            i.get("id")
                .or_else(|| i.get("type"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("recipe {name}: entry without type"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(Recipe {
        name,
        title,
        description,
        place,
        ids,
        yaml,
    })
}

pub fn all() -> Vec<Recipe> {
    FILES
        .iter()
        .filter_map(|(n, t)| parse(n, t).inspect_err(|e| tracing::error!("{e:#}")).ok())
        .collect()
}

pub fn get(name: &str) -> Option<Recipe> {
    FILES
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(n, t)| parse(n, t).ok())
}

fn region<'a>(layout: &'a Layout, name: &str) -> Option<&'a Vec<String>> {
    layout
        .regions()
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
}

/// Add a recipe to a config file's text, keeping the user's comments and
/// formatting: its integrations go under `integrations:`, and its first id
/// goes at the end of the recipe's layout region. Returns the new text.
pub fn add_to(text: &str, recipe: &Recipe) -> anyhow::Result<String> {
    let current: Config =
        serde_yaml::from_str(text).map_err(|e| anyhow::anyhow!("fix the config first: {e}"))?;
    for id in &recipe.ids {
        if current.integrations.iter().any(|i| i.id() == id) {
            anyhow::bail!(
                "there's already an integration with id `{id}`. To add another, paste the recipe yourself and give it a different `id:`"
            );
        }
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let top = |l: &str, key: &str| l.starts_with(&format!("{key}:"));

    // 1. Integrations.
    let block: Vec<String> = recipe.yaml.lines().map(str::to_string).collect();
    match lines.iter().position(|l| top(l, "integrations")) {
        Some(i) => {
            let rest = lines[i]["integrations:".len()..].trim();
            if rest.starts_with("[]") {
                lines[i] = "integrations:".into();
            } else if !rest.is_empty() && !rest.starts_with('#') {
                anyhow::bail!(
                    "can't add to `integrations:` written on one line; paste the recipe in yourself"
                );
            }
            // Match the indentation of the existing list items.
            let indent = lines[i + 1..]
                .iter()
                .find(|l| {
                    let t = l.trim_start();
                    t.starts_with("- ") || t == "-"
                })
                .map_or(2, |l| l.len() - l.trim_start().len());
            let pad = " ".repeat(indent);
            let insert: Vec<String> = block
                .iter()
                .map(|l| {
                    if l.is_empty() {
                        String::new()
                    } else {
                        format!("{pad}{l}")
                    }
                })
                .collect();
            lines.splice(i + 1..i + 1, insert);
        }
        None => {
            lines.push(String::new());
            lines.push("integrations:".into());
            lines.extend(block.iter().map(|l| {
                if l.is_empty() {
                    String::new()
                } else {
                    format!("  {l}")
                }
            }));
        }
    }

    // 2. Layout.
    let id = &recipe.ids[0];
    let place = recipe.place.as_str();
    anyhow::ensure!(
        region(&current.layout, place).is_some(),
        "recipe {}: unknown region {place}",
        recipe.name
    );
    let layout_at = lines.iter().position(|l| top(l, "layout"));
    let in_block = |start: usize, lines: &[String]| {
        let end = lines[start + 1..]
            .iter()
            .position(|l| !l.is_empty() && !l.starts_with(' ') && !l.starts_with('#'))
            .map_or(lines.len(), |e| start + 1 + e);
        start + 1..end
    };
    let mut placed = false;
    if let Some(li) = layout_at {
        let range = in_block(li, &lines);
        let key = format!("{place}:");
        if let Some(ri) = range
            .clone()
            .find(|&j| lines[j].trim_start().starts_with(&key))
        {
            let after = lines[ri].trim_start()[key.len()..].trim().to_string();
            if let (Some(open), Some(close)) = (lines[ri].find('['), lines[ri].rfind(']')) {
                // Flow style: `side: [a, b]`.
                let inner = lines[ri][open + 1..close].trim().to_string();
                let new_inner = if inner.is_empty() {
                    id.clone()
                } else {
                    format!("{inner}, {id}")
                };
                lines[ri] = format!(
                    "{}[{new_inner}]{}",
                    &lines[ri][..open],
                    &lines[ri][close + 1..]
                );
                placed = true;
            } else if after.is_empty() || after.starts_with('#') {
                // Block style: `side:` then `- a` lines.
                let mut last = ri;
                let mut item_indent = None;
                for (j, line) in lines.iter().enumerate().take(range.end).skip(ri + 1) {
                    let t = line.trim_start();
                    if t.starts_with("- ") {
                        last = j;
                        item_indent = Some(line.len() - t.len());
                    } else if !t.is_empty() && !t.starts_with('#') {
                        break;
                    }
                }
                let indent =
                    item_indent.unwrap_or(lines[ri].len() - lines[ri].trim_start().len() + 2);
                lines.insert(last + 1, format!("{}- {id}", " ".repeat(indent)));
                placed = true;
            }
        }
    }
    if !placed {
        // Region not written out: it uses the default, so spell that out plus the new id.
        let mut ids = region(&current.layout, place).cloned().unwrap_or_default();
        ids.push(id.clone());
        let line = format!("  {place}: [{}]", ids.join(", "));
        match layout_at {
            Some(li) => {
                let rest = lines[li]["layout:".len()..].trim();
                anyhow::ensure!(
                    rest.is_empty() || rest.starts_with('#'),
                    "can't add to `layout:` written on one line; add `{id}` to it yourself"
                );
                lines.insert(li + 1, line);
            }
            None => {
                lines.push(String::new());
                lines.push("layout:".into());
                lines.push(line);
            }
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    // Make sure the result still parses before handing it back.
    let check: Config = serde_yaml::from_str(&out).map_err(|e| {
        anyhow::anyhow!("couldn't add the recipe automatically ({e}); paste it in yourself")
    })?;
    anyhow::ensure!(
        region(&check.layout, place).is_some_and(|r| r.contains(id)),
        "couldn't place `{id}` in the layout automatically; add it to `{place}` yourself"
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_recipe_file_is_listed_and_valid() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/recipes");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .trim_end_matches(".yaml")
                    .to_string()
            })
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = FILES.iter().map(|(n, _)| n.to_string()).collect();
        listed.sort();
        assert_eq!(
            on_disk, listed,
            "add new recipe files to FILES in src/core/recipes.rs"
        );
        for (name, text) in FILES {
            let r = parse(name, text).unwrap();
            assert!(!r.title.is_empty() && r.description.len() > 20, "{name}");
            assert!(
                region(&Layout::default(), &r.place).is_some(),
                "{name}: bad place"
            );
        }
    }

    #[test]
    fn adds_to_flow_style_layout() {
        let text = "timezone: Europe/London\n# my comment\nlayout:\n  side: [tasks.list] # keep\nintegrations:\n  - type: tasks\n    file: t.md\n";
        let out = add_to(text, &get("bitcoin").unwrap()).unwrap();
        assert!(out.contains("# my comment"));
        assert!(out.contains("  side: [tasks.list] # keep"));
        assert!(out.contains("  header: [weather.now, bitcoin]"), "{out}");
        assert!(
            out.contains("integrations:\n  - type: http\n    id: bitcoin\n"),
            "{out}"
        );
        assert!(out.contains("  - type: tasks"));
    }

    #[test]
    fn adds_to_block_style_and_zero_indent() {
        let text = "layout:\n  side:\n    - tasks.list\n    - calendar.tomorrow\nintegrations:\n- type: tasks\n  file: t.md\n";
        let out = add_to(text, &get("news-headlines").unwrap()).unwrap();
        assert!(
            out.contains("integrations:\n- type: rss\n  id: news\n"),
            "{out}"
        );
        assert!(out.contains("  main: [calendar.agenda, news]"), "{out}");
        let out = add_to(&out, &get("phone-steps").unwrap()).unwrap();
        assert!(
            out.contains("    - calendar.tomorrow\n    - steps\n"),
            "{out}"
        );
    }

    #[test]
    fn adds_when_sections_are_missing_and_refuses_duplicates() {
        let out = add_to("timezone: Europe/London\n", &get("dad-joke").unwrap()).unwrap();
        assert!(
            out.contains("integrations:\n  - type: http\n    id: joke"),
            "{out}"
        );
        assert!(
            out.contains(
                "layout:\n  side: [tasks.list, calendar.tomorrow, weather.tomorrow, joke]"
            ),
            "{out}"
        );
        let err = add_to(&out, &get("dad-joke").unwrap())
            .unwrap_err()
            .to_string();
        assert!(err.contains("already an integration with id `joke`"));
        let out = add_to("integrations: []\n", &get("bitcoin").unwrap()).unwrap();
        assert!(out.starts_with("integrations:\n  - type: http"), "{out}");
    }
}
