//! Headlines from RSS or Atom feeds: news sites, blogs, podcasts, YouTube
//! channels, GitHub releases…
//!
//! ```yaml
//! - type: rss
//!   id: news
//!   title: News
//!   feeds:
//!     - https://feeds.bbci.co.uk/news/rss.xml
//!     - https://www.theverge.com/rss/index.xml
//! ```
//!
//! Several feeds are merged, newest first. Panel: `headlines`.

use chrono::FixedOffset;

use crate::core::prelude::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RssConfig {
    /// Feed URLs (RSS 2.0 or Atom).
    #[serde(default)]
    pub feeds: Vec<String>,
    /// Or just one.
    pub feed: Option<String>,
    #[serde(default = "default_title")]
    pub title: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Show the feed's name next to each headline (default: when merging feeds).
    pub show_source: Option<bool>,
    #[serde(default = "default_every")]
    pub every: String,
}

fn default_title() -> String {
    "Headlines".into()
}
fn default_limit() -> usize {
    8
}
fn default_every() -> String {
    "30m".into()
}

pub struct Rss {
    cfg: RssConfig,
    feeds: Vec<String>,
    every: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Headline {
    pub title: String,
    pub source: String,
    pub link: String,
    /// Unix time, 0 if the feed gave no date.
    pub epoch: i64,
}

#[derive(Serialize)]
struct View<'a> {
    title: &'a str,
    items: &'a [Headline],
    more: usize,
    scroll: bool,
}

/// Parse an RSS 2.0, RSS 1.0 (RDF) or Atom document.
pub fn parse_feed(xml: &str) -> anyhow::Result<(String, Vec<Headline>)> {
    // roxmltree rejects DTDs by default; feeds rarely have them, but allow it.
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, opts)
        .map_err(|e| anyhow::anyhow!("not a valid feed: {e}"))?;
    let root = doc.root_element();
    let child_text = |n: roxmltree::Node, name: &str| -> String {
        n.children()
            .find(|c| c.is_element() && c.tag_name().name() == name)
            .map(|c| {
                c.descendants()
                    .filter(|d| d.is_text())
                    .filter_map(|d| d.text())
                    .collect::<String>()
            })
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
    let is_atom = root.tag_name().name() == "feed";
    let channel = if is_atom {
        root
    } else {
        root.children()
            .find(|c| c.tag_name().name() == "channel")
            .unwrap_or(root)
    };
    let source = child_text(channel, "title");
    let entry_tag = if is_atom { "entry" } else { "item" };
    // RSS 1.0 puts items next to the channel, RSS 2.0 inside it.
    let items = root
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == entry_tag);
    let mut out = vec![];
    for it in items {
        let title = child_text(it, "title");
        if title.is_empty() {
            continue;
        }
        let link = if is_atom {
            it.children()
                .filter(|c| c.tag_name().name() == "link")
                .find(|c| c.attribute("rel").is_none_or(|r| r == "alternate"))
                .and_then(|c| c.attribute("href"))
                .unwrap_or_default()
                .to_string()
        } else {
            child_text(it, "link")
        };
        let date = ["pubDate", "published", "updated", "date"]
            .iter()
            .map(|t| child_text(it, t))
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        out.push(Headline {
            title,
            source: source.clone(),
            link,
            epoch: parse_date(&date).map_or(0, |d| d.timestamp()),
        });
    }
    Ok((source, out))
}

fn parse_date(s: &str) -> Option<DateTime<FixedOffset>> {
    let s = s.trim();
    DateTime::parse_from_rfc2822(s)
        .or_else(|_| DateTime::parse_from_rfc3339(s))
        // Some feeds use "GMT"/"UTC" names rfc2822 parsing already handles;
        // others write RFC 3339 without a zone.
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                .map(|n| n.and_utc().fixed_offset())
        })
        .ok()
}

impl Source for Rss {
    const KIND: &'static str = "rss";
    const DESCRIPTION: &'static str = "Headlines from RSS or Atom feeds (news, blogs, podcasts, YouTube, GitHub releases), merged newest first. Panel: headlines.";
    const EXAMPLE: &'static str = "- type: rss\n  id: news\n  title: News\n  feeds:\n    - https://feeds.bbci.co.uk/news/rss.xml\n  limit: 6";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[(
        "rss/headlines.html",
        include_str!("../../templates/panels/rss/headlines.html"),
    )];
    const CSS: &'static str = include_str!("../../templates/panels/rss/style.css");

    type Config = RssConfig;
    type Data = Vec<Headline>;

    fn new(cfg: RssConfig, _core: &Config) -> anyhow::Result<Self> {
        let mut feeds = cfg.feeds.clone();
        feeds.extend(cfg.feed.clone());
        anyhow::ensure!(
            !feeds.is_empty(),
            "add at least one feed URL under `feeds:`"
        );
        let feeds = feeds
            .iter()
            .map(|f| crate::core::config::expand_env(f))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let every = super::display::parse_every(&cfg.every)?.max(300);
        Ok(Self { cfg, feeds, every })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.every)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<Vec<Headline>> {
        let mut all = vec![];
        let mut errors = vec![];
        for (i, url) in self.feeds.iter().enumerate() {
            let r = async {
                let resp = ctx
                    .http
                    .get(url)
                    .send()
                    .await
                    .map_err(|e| e.without_url())?
                    .error_for_status()
                    .map_err(|e| e.without_url())?;
                parse_feed(&resp.text().await.map_err(|e| e.without_url())?)
            }
            .await;
            match r {
                Ok((_, items)) => all.extend(items),
                Err(e) => errors.push(format!("feed {}: {e:#}", i + 1)),
            }
        }
        // One broken feed shouldn't hide the others.
        if all.is_empty() && !errors.is_empty() {
            anyhow::bail!(errors.join("; "));
        }
        for e in errors {
            tracing::warn!("rss: {e}");
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.epoch));
        all.dedup_by(|a, b| a.title == b.title);
        all.truncate(50);
        Ok(all)
    }

    fn demo(&self, now: DateTime<Tz>) -> Option<Vec<Headline>> {
        let t = now.timestamp();
        let h = |title: &str, source: &str, mins: i64| Headline {
            title: title.into(),
            source: source.into(),
            link: String::new(),
            epoch: t - mins * 60,
        };
        Some(vec![
            h(
                "Council approves new cycle lanes for the city centre",
                "Local News",
                25,
            ),
            h("The quiet comeback of e-ink screens", "Tech Weekly", 80),
            h("Five recipes for a cold winter evening", "Food Blog", 190),
            h(
                "Rail engineering works planned this weekend",
                "Local News",
                300,
            ),
        ])
    }

    fn panels(&self, items: &Vec<Headline>, _ctx: &RenderCtx) -> Vec<Panel> {
        let show_source = self.cfg.show_source.unwrap_or(self.feeds.len() > 1);
        let limit = self.cfg.limit.max(1);
        let shown: Vec<Headline> = items
            .iter()
            .take(limit)
            .map(|h| Headline {
                source: if show_source {
                    h.source.clone()
                } else {
                    String::new()
                },
                ..h.clone()
            })
            .collect();
        let view = View {
            title: &self.cfg.title,
            items: &shown,
            more: items.len().saturating_sub(limit),
            scroll: false,
        };
        vec![Panel::new("headlines", "rss/headlines.html", &view).grow()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss2() {
        let xml = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Example News</title>
            <item><title>First &amp; foremost</title><link>https://e.x/1</link><pubDate>Tue, 17 Nov 2026 10:00:00 GMT</pubDate></item>
            <item><title><![CDATA[Second]]></title><pubDate>Tue, 17 Nov 2026 09:00:00 +0000</pubDate></item>
            </channel></rss>"#;
        let (src, items) = parse_feed(xml).unwrap();
        assert_eq!(src, "Example News");
        assert_eq!(items[0].title, "First & foremost");
        assert_eq!(items[0].link, "https://e.x/1");
        assert_eq!(items[1].title, "Second");
        assert_eq!(items[0].epoch - items[1].epoch, 3600);
    }

    #[test]
    fn atom() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Blog</title>
            <entry><title type="html">Hello</title><link rel="alternate" href="https://b.x/hello"/><updated>2026-11-17T10:00:00Z</updated></entry>
            </feed>"#;
        let (src, items) = parse_feed(xml).unwrap();
        assert_eq!(
            (
                src.as_str(),
                items[0].title.as_str(),
                items[0].link.as_str()
            ),
            ("Blog", "Hello", "https://b.x/hello")
        );
        assert!(items[0].epoch > 0);
    }

    #[test]
    fn rejects_html() {
        assert!(parse_feed("<html><body>not a feed").is_err());
    }
}
