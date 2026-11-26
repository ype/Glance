//! All available integrations. To add one, write `src/integrations/<name>.rs`
//! implementing [`Source`](crate::core::source::Source), add its templates
//! under `templates/panels/<name>/`, and add one line below.
//! See `docs/integrations.md`.

pub mod bluesky;
pub mod calendar;
pub mod reminders;
pub mod tasks;
pub mod weather;

use crate::core::source::{Registration, register};

pub static REGISTRY: &[Registration] = &[
    register::<calendar::Calendar>(),
    register::<weather::Weather>(),
    register::<tasks::Tasks>(),
    register::<reminders::Reminders>(),
    register::<bluesky::Bluesky>(),
];
