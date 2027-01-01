//! The framework: everything that isn't a specific integration.

pub mod app;
pub mod config;
pub mod display;
pub mod http;
pub mod logs;
pub mod picture;
pub mod recipes;
pub mod server;
pub mod source;
pub mod starter;
pub mod time;
pub mod views;

/// Things integrations typically need, in one import.
pub mod prelude {
    pub use super::config::{Config, Units};
    pub use super::source::{FetchCtx, Panel, RenderCtx, Source};
    pub use super::time::{day_start, fmt_duration, localize, next_day};
    pub use chrono::{DateTime, Duration as ChronoDuration, Timelike};
    pub use chrono_tz::Tz;
    pub use serde::{Deserialize, Serialize};
    pub use std::time::Duration;
}
