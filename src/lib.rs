//! Daily dashboard: a glanceable e-ink page built from pluggable integrations.
//!
//! - `core`: the framework (config, scheduling, layout, server, settings).
//! - `integrations`: calendar, weather, tasks, bluesky… one module each.

pub mod core;
pub mod integrations;

/// JNI entry point for the Android app. Compiled everywhere so it can be
/// tested from a desktop JVM (see `android/hosttest`).
mod android;
