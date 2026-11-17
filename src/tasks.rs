//! Tasks from a markdown checklist: `- [ ] open`, `- [x] done`, `- [ ] ! pinned`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Task {
    pub text: String,
    pub important: bool,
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
