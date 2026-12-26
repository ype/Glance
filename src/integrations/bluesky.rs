//! Recent Bluesky posts from a few accounts or a feed. Uses the public
//! AppView API, so no account or key is needed.
//!
//! This is the reference example for writing an integration: a config
//! struct, a data type, `fetch`, `panels`, and a template. See
//! `docs/integrations.md`.
//!
//! Panel: `feed`.

use crate::core::prelude::*;

const API: &str = "https://public.api.bsky.app/xrpc";

// 1. Settings, parsed from this integration's block in the config file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlueskyConfig {
    /// Handles whose posts to show, merged newest first.
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Or a feed generator, e.g. `at://did:plc:…/app.bsky.feed.generator/…`.
    pub feed: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub include_reposts: bool,
    #[serde(default = "default_title")]
    pub title: String,
    #[serde(default = "default_refresh")]
    pub refresh_minutes: u64,
}

fn default_limit() -> usize {
    6
}
fn default_title() -> String {
    "Bluesky".into()
}
fn default_refresh() -> u64 {
    10
}

// 2. The data `fetch` produces. Plain structs; `Serialize` so the template can read it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Post {
    pub author: String,
    pub handle: String,
    pub text: String,
    pub created_epoch: i64,
    pub likes: u64,
    pub reposted_by: Option<String>,
}

pub struct Bluesky {
    cfg: BlueskyConfig,
}

// 3. The integration itself.
impl Source for Bluesky {
    const KIND: &'static str = "bluesky";
    const DESCRIPTION: &'static str =
        "Recent posts from Bluesky accounts or a feed (public, no login). Panel: feed.";
    const EXAMPLE: &'static str =
        "- type: bluesky\n  accounts: [bsky.app, atproto.com]\n  limit: 6";
    const TEMPLATES: &'static [(&'static str, &'static str)] = &[(
        "bluesky/feed.html",
        include_str!("../../templates/panels/bluesky/feed.html"),
    )];
    const CSS: &'static str = include_str!("../../templates/panels/bluesky/style.css");

    type Config = BlueskyConfig;
    type Data = Vec<Post>;

    fn new(cfg: BlueskyConfig, _core: &Config) -> anyhow::Result<Self> {
        if cfg.accounts.is_empty() && cfg.feed.is_none() {
            anyhow::bail!("set `accounts` (a list of handles) or `feed`");
        }
        Ok(Self { cfg })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.cfg.refresh_minutes.max(2) * 60)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<Vec<Post>> {
        let n = self.cfg.limit.clamp(1, 30);
        let mut posts = Vec::new();
        if let Some(feed) = &self.cfg.feed {
            let r: FeedResponse = ctx
                .get_json(&format!(
                    "{API}/app.bsky.feed.getFeed?feed={}&limit={n}",
                    enc(feed)
                ))
                .await?;
            posts.extend(r.into_posts());
        }
        for actor in &self.cfg.accounts {
            let url = format!(
                "{API}/app.bsky.feed.getAuthorFeed?actor={}&limit={n}&filter=posts_no_replies",
                enc(actor)
            );
            let r: FeedResponse = ctx.get_json(&url).await?;
            posts.extend(r.into_posts());
        }
        if !self.cfg.include_reposts {
            posts.retain(|p| p.reposted_by.is_none());
        }
        posts.sort_by_key(|p| std::cmp::Reverse(p.created_epoch));
        posts.dedup_by(|a, b| a.text == b.text && a.handle == b.handle);
        posts.truncate(n);
        Ok(posts)
    }

    fn demo(&self, now: DateTime<Tz>) -> Option<Vec<Post>> {
        // Anchor on the hour: data that shifts every minute would force a redraw every minute.
        let hour = day_start(now) + ChronoDuration::hours(now.hour() as i64);
        let ago = |m: i64| (hour - ChronoDuration::minutes(m)).timestamp();
        let p = |author: &str, handle: &str, text: &str, m, likes| Post {
            author: author.into(),
            handle: handle.into(),
            text: text.into(),
            created_epoch: ago(m),
            likes,
            reposted_by: None,
        };
        Some(vec![
            p(
                "Bluesky",
                "bsky.app",
                "Custom feeds now support pinning to the top of your home screen.",
                42,
                1840,
            ),
            p(
                "Ada",
                "ada.example.com",
                "Finally finished the e-ink dashboard. The trick was only redrawing when something changes.",
                135,
                63,
            ),
            p(
                "Weather Desk",
                "weather.example.com",
                "Showers clearing by evening, cold and bright tomorrow.",
                260,
                12,
            ),
        ])
    }

    // 4. Data → panels. Relative times ("12m") are rendered in the browser
    // from `created_epoch`, so this data only changes when new posts arrive.
    fn panels(&self, posts: &Vec<Post>, _ctx: &RenderCtx) -> Vec<Panel> {
        #[derive(Serialize)]
        struct Feed<'a> {
            title: &'a str,
            posts: &'a [Post],
        }
        vec![
            Panel::new(
                "feed",
                "bluesky/feed.html",
                Feed {
                    title: &self.cfg.title,
                    posts,
                },
            )
            .grow(),
        ]
    }
}

// ---------------------------------------------------------------------------
// API types (only the fields we use)

#[derive(Deserialize)]
struct FeedResponse {
    feed: Vec<FeedItem>,
}
#[derive(Deserialize)]
struct FeedItem {
    post: ApiPost,
    reason: Option<Reason>,
}
#[derive(Deserialize)]
struct ApiPost {
    author: Author,
    record: Record,
    #[serde(rename = "likeCount", default)]
    like_count: u64,
    #[serde(rename = "indexedAt")]
    indexed_at: Option<String>,
}
#[derive(Deserialize)]
struct Author {
    handle: String,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}
#[derive(Deserialize)]
struct Record {
    #[serde(default)]
    text: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
}
#[derive(Deserialize)]
struct Reason {
    #[serde(rename = "$type")]
    kind: String,
    by: Option<Author>,
}

impl FeedResponse {
    fn into_posts(self) -> impl Iterator<Item = Post> {
        self.feed
            .into_iter()
            .filter(|i| !i.post.record.text.trim().is_empty())
            .map(|i| {
                let p = i.post;
                let ts = p.record.created_at.or(p.indexed_at).unwrap_or_default();
                Post {
                    author: p
                        .author
                        .display_name
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or_else(|| p.author.handle.clone()),
                    handle: p.author.handle,
                    text: p
                        .record
                        .text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    created_epoch: chrono::DateTime::parse_from_rfc3339(&ts)
                        .map(|t| t.timestamp())
                        .unwrap_or(0),
                    likes: p.like_count,
                    reposted_by: i
                        .reason
                        .filter(|r| r.kind.ends_with("reasonRepost"))
                        .map(|r| {
                            r.by.map(|b| b.display_name.unwrap_or(b.handle))
                                .unwrap_or_default()
                        }),
                }
            })
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_feed_and_marks_reposts() {
        let json = r#"{"feed": [
          {"post": {"author": {"handle": "a.bsky.social", "displayName": "Ann"},
                    "record": {"text": "hello\nworld", "createdAt": "2026-11-17T10:00:00.000Z"},
                    "likeCount": 3, "indexedAt": "2026-11-17T10:00:01Z"}},
          {"post": {"author": {"handle": "b.bsky.social"},
                    "record": {"text": "reposted", "createdAt": "2026-11-17T09:00:00Z"}},
           "reason": {"$type": "app.bsky.feed.defs#reasonRepost", "by": {"handle": "a.bsky.social", "displayName": "Ann"}}},
          {"post": {"author": {"handle": "c.bsky.social"}, "record": {"text": "   "}}}
        ]}"#;
        let posts: Vec<Post> = serde_json::from_str::<FeedResponse>(json)
            .unwrap()
            .into_posts()
            .collect();
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].author, "Ann");
        assert_eq!(posts[0].text, "hello world");
        assert_eq!(posts[1].author, "b.bsky.social");
        assert_eq!(posts[1].reposted_by.as_deref(), Some("Ann"));
    }

    #[test]
    fn encodes_feed_uris() {
        assert_eq!(
            enc("at://did:plc:x/app.bsky.feed.generator/y"),
            "at%3A%2F%2Fdid%3Aplc%3Ax%2Fapp.bsky.feed.generator%2Fy"
        );
    }
}
