//! To-dos from a markdown checklist file, or listed directly in the config.
//!
//! In a file: `- [ ] open`, `- [x] done` (hidden), `- [ ] ! pinned`.
//! Panel: `list`.

use std::path::PathBuf;

use crate::core::prelude::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TasksConfig {
    /// Markdown file, relative to the config file. Re-read every 30 s, so a
    /// file synced with Syncthing/Dropbox/Obsidian shows edits quickly.
    pub file: Option<PathBuf>,
    /// Or list tasks right here. Prefix with "!" to pin.
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default = "default_title")]
    pub title: String,
}

fn default_title() -> String {
    "To do".into()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Task {
    pub text: String,
    pub important: bool,
}

pub struct Tasks {
    cfg: TasksConfig,
    file: Option<PathBuf>,
}

impl Source for Tasks {
    const KIND: &'static str = "tasks";
    const DESCRIPTION: &'static str =
        "A to-do list from a markdown checklist file or from the config. Panel: list.";
    const EXAMPLE: &'static str = "- type: tasks\n  file: tasks.md          # or:\n  # items: [\"! Pinned task\", \"Another task\"]";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[(
        "tasks/list.html",
        include_str!("../../templates/panels/tasks/list.html"),
    )];
    const CSS: &'static str = include_str!("../../templates/panels/tasks/style.css");

    type Config = TasksConfig;
    type Data = Vec<Task>;

    fn new(cfg: TasksConfig, core: &Config) -> anyhow::Result<Self> {
        let file = cfg.file.as_deref().map(|p| core.resolve_path(p));
        Ok(Self { cfg, file })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(30)
    }

    async fn fetch(&self, _ctx: &FetchCtx) -> anyhow::Result<Vec<Task>> {
        let mut text: String = self
            .cfg
            .items
            .iter()
            .map(|i| format!("- [ ] {i}\n"))
            .collect();
        if let Some(f) = &self.file {
            let content = tokio::fs::read_to_string(f)
                .await
                .map_err(|e| anyhow::anyhow!("can't read {}: {e}", f.display()))?;
            text.push_str(&content);
        }
        Ok(parse(&text))
    }

    fn demo(&self, _now: DateTime<Tz>) -> Option<Vec<Task>> {
        Some(parse(
            "- [ ] ! Book flights for December\n- [ ] Reply to landlord about boiler\n\
             - [ ] Send Priya the planning doc draft\n- [x] Pay council tax\n\
             - [ ] Order birthday flowers\n- [ ] Renew car insurance\n",
        ))
    }

    fn panels(&self, tasks: &Vec<Task>, _ctx: &RenderCtx) -> Vec<Panel> {
        #[derive(Serialize)]
        struct List<'a> {
            title: &'a str,
            tasks: &'a [Task],
        }
        vec![
            Panel::new(
                "list",
                "tasks/list.html",
                List {
                    title: &self.cfg.title,
                    tasks,
                },
            )
            .grow(),
        ]
    }
}

pub fn parse(text: &str) -> Vec<Task> {
    let mut tasks: Vec<Task> = text
        .lines()
        .filter_map(|line| {
            let l = line.trim_start();
            let l = l
                .strip_prefix("- ")
                .or_else(|| l.strip_prefix("* "))
                .or_else(|| l.strip_prefix("+ "))?;
            let body = l.strip_prefix("[ ] ")?.trim();
            if body.is_empty() {
                return None;
            }
            let (important, body) = match body.strip_prefix('!') {
                Some(b) => (true, b.trim()),
                None => (false, body),
            };
            Some(Task {
                text: body.to_string(),
                important,
            })
        })
        .collect();
    tasks.sort_by_key(|t| !t.important); // stable: keeps file order otherwise
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_checklist() {
        let md = "# Today\n- [ ] Buy milk\n- [x] Done thing\n  * [ ] ! Renew passport\nnot a task\n- [ ]\n";
        let t = parse(md);
        assert_eq!(
            t,
            vec![
                Task {
                    text: "Renew passport".into(),
                    important: true
                },
                Task {
                    text: "Buy milk".into(),
                    important: false
                },
            ]
        );
    }
}
