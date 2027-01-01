//! All available integrations. To add one, write `src/integrations/<name>.rs`
//! implementing [`Source`](crate::core::source::Source), add its templates
//! under `templates/panels/<name>/`, and add one line below.
//! See `docs/integrations.md`.
//!
//! Many things need no new code at all: `http` (any JSON API), `rss` (any
//! feed) and `push` (data sent from elsewhere) are configured in YAML.

pub mod bluesky;
pub mod calendar;
pub mod display;
pub mod http;
pub mod mail;
pub mod push;
pub mod reminders;
pub mod rss;
pub mod script;
pub mod tasks;
pub mod weather;

use crate::core::source::{Registration, register};

pub static REGISTRY: &[Registration] = &[
    register::<calendar::Calendar>(),
    register::<weather::Weather>(),
    register::<tasks::Tasks>(),
    register::<reminders::Reminders>(),
    register::<bluesky::Bluesky>(),
    register::<mail::Mail>(),
    // No-code integrations: configured entirely in YAML.
    register::<http::Http>(),
    register::<rss::Rss>(),
    register::<push::Push>(),
    // Script plugins: a few lines of Rhai, loaded at runtime.
    register::<script::Script>(),
];
