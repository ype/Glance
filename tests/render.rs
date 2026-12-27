//! Renders the whole page with every integration in demo mode, so a broken
//! template or layout fails the build instead of the wall display.

use std::path::Path;

use glance::core::{app::App, config::Config, starter, time};

fn demo_config(extra: &str) -> Config {
    let text = starter::starter_config("Europe/London") + extra;
    Config::parse(&text, Path::new(".")).unwrap()
}

fn at(app: &App, s: &str) -> chrono::DateTime<chrono_tz::Tz> {
    time::localize(
        &app.runtime().tz,
        chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap(),
    )
}

#[tokio::test]
async fn every_panel_renders() {
    let mut cfg = demo_config("\n  - type: bluesky\n    accounts: [bsky.app]\n");
    cfg.layout.side.insert(0, "bluesky.feed".into());
    let app = App::new(cfg, None).unwrap();
    let now = at(&app, "2026-11-17T10:40");
    let html = app.html(now).unwrap();

    assert!(
        !html.contains("failed to render"),
        "a panel template failed"
    );
    for expected in [
        "Tuesday",                      // header
        "Design review: onboarding v2", // calendar.focus / agenda
        "data-bar-start",               // calendar.daybar
        "Book flights for December",    // tasks.list
        "Wednesday",                    // calendar.tomorrow
        "Partly cloudy",                // weather.now
        "class=\"hours\"",              // weather.hourly
        "Custom feeds now support",     // bluesky.feed
        "Demo data",
    ] {
        assert!(html.contains(expected), "missing {expected:?}");
    }

    let page = app.page(now);
    let placed: Vec<_> = page
        .regions
        .values()
        .flatten()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(placed.len(), 9, "{placed:?}");
    // Redraw when the current meeting ends at 11:00.
    assert_eq!(
        page.next_change_epoch,
        at(&app, "2026-11-17T11:00").timestamp()
    );
    // Version ignores the clock.
    assert_eq!(page.version, app.page(at(&app, "2026-11-17T10:41")).version);
}

#[tokio::test]
async fn unknown_integration_is_a_clear_error() {
    let cfg = Config::parse("integrations:\n  - type: nope\n", Path::new(".")).unwrap();
    let err = App::new(cfg, None).err().unwrap().to_string();
    assert!(
        err.contains("unknown integration type \"nope\"") && err.contains("bluesky"),
        "{err}"
    );
}

#[tokio::test]
async fn bad_settings_are_rejected_and_not_saved() {
    let dir = std::env::temp_dir().join(format!("dd-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    let good = starter::starter_config("UTC");
    std::fs::write(&path, &good).unwrap();
    let app = App::new(Config::load(&path).unwrap(), Some(path.clone())).unwrap();

    let err = app
        .apply_config_text("integrations:\n  - type: weather\n    latitude: oops\n")
        .unwrap_err();
    assert!(format!("{err:#}").contains("weather"), "{err:#}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), good);

    let better = good.replace("demo: true", "demo: false");
    app.apply_config_text(&better).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), better);
    assert!(!app.runtime().config.demo);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn layout_supports_rotation() {
    let app = App::new(demo_config(""), None).unwrap();
    let html = app.html(at(&app, "2026-11-17T10:40")).unwrap();

    // Both orientations are laid out by CSS, and text is sized by the short edge.
    assert!(html.contains("@media (orientation: landscape)"));
    assert!(html.contains("font-size: 2.55vmin"));
    // The page re-lays itself out when the screen rotates.
    assert!(html.contains("addEventListener(\"resize\""));

    // An attached panel moves with the one above it (weather.tomorrow under
    // calendar.tomorrow), so they stay together when the side column goes horizontal.
    let tomorrow = html.find("data-panel=\"calendar.tomorrow\"").unwrap();
    let weather = html.find("data-panel=\"weather.tomorrow\"").unwrap();
    let group_start = html[..tomorrow].rfind("<div class=\"pgroup").unwrap();
    assert!(
        !html[group_start + 1..weather].contains("<div class=\"pgroup"),
        "weather.tomorrow should share calendar.tomorrow's group"
    );

    // Finished events are hidden first when space is short.
    assert!(html.contains("class=\"ev fit fit-low past\""));
}

#[tokio::test]
async fn weekend_view_hides_work_and_switches_on_time() {
    let extra = "
views:
  - name: Weekend
    when:
      - days: [fri]
        from: \"18:00\"
      - days: [sat, sun]
    hide:
      calendar: [Work]
    layout:
      side: [weather.tomorrow]
";
    let app = App::new(demo_config(extra), None).unwrap();

    // Friday morning: normal view, work meetings shown.
    let fri = at(&app, "2026-11-27T10:40");
    let html = app.html(fri).unwrap();
    assert!(html.contains("Design review: onboarding v2")); // a Work event
    assert!(!html.contains("class=\"view-name\""));
    assert!(html.contains("data-panel=\"tasks.list\""));
    // ...and the page knows to redraw at 18:00 when the weekend starts
    // (no demo event boundary falls at exactly 18:00).
    let page = app.page(at(&app, "2026-11-27T17:50"));
    assert_eq!(
        page.next_change_epoch,
        at(&app, "2026-11-27T18:00").timestamp()
    );

    // Saturday: Work feed hidden everywhere, Personal kept, layout swapped.
    let sat = at(&app, "2026-11-28T10:40");
    let page = app.page(sat);
    assert_eq!(page.view, "Weekend");
    let html = app.html(sat).unwrap();
    assert!(!html.contains("Design review") && !html.contains("Team standup"));
    assert!(html.contains("Lunch with Sam") && html.contains("Gym")); // Personal
    assert!(html.contains("class=\"view-name\">Weekend"));
    assert!(
        !html.contains("data-panel=\"tasks.list\""),
        "side region replaced"
    );
    // The day bar summary only counts what's shown.
    assert!(
        !html.contains("8 events"),
        "work events excluded from the summary"
    );
}

#[test]
fn view_typos_are_caught_when_saving() {
    let err = Config::parse(
        &(starter::starter_config("UTC")
            + "\nviews:\n  - name: W\n    when: [{days: [sat]}]\n    hide: {calender: [Work]}\n"),
        Path::new("."),
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("isn't an integration id"),
        "{err:#}"
    );
}

#[tokio::test]
async fn pig_companion_on_the_day_bar() {
    let mut cfg = demo_config("");
    let cal = cfg
        .integrations
        .iter_mut()
        .find(|i| i.kind == "calendar")
        .unwrap();
    cal.settings
        .insert("companion".into(), serde_yaml::Value::String("pig".into()));
    cfg.views = serde_yaml::from_str(
        "- name: Work hours\n  when: [{days: [weekdays], from: \"09:00\", to: \"12:00\"}]\n  hide: {calendar: [pig]}\n",
    )
    .unwrap();
    let app = App::new(cfg, None).unwrap();
    let state = |t: &str| {
        let html = app.html(at(&app, t)).unwrap();
        html.split("nowmark pet pet-")
            .nth(1)
            .map(|s| s.split('"').next().unwrap().to_string())
    };

    // Saturday (no view): asleep early, in a meeting, done after the last event, asleep at night.
    assert_eq!(state("2026-11-28T06:30").as_deref(), Some("sleep"));
    assert_eq!(state("2026-11-28T10:40").as_deref(), Some("meeting"));
    assert_eq!(state("2026-11-28T08:30").as_deref(), Some("walk"));
    assert_eq!(state("2026-11-28T21:30").as_deref(), Some("done"));
    assert_eq!(state("2026-11-28T22:30").as_deref(), Some("sleep"));
    // A view can hide it: weekday mornings here.
    assert_eq!(state("2026-11-27T10:40"), None);
    assert!(state("2026-11-27T12:30").is_some());

    // Two pixel-art frames, swapped client-side once a minute...
    let html = app.html(at(&app, "2026-11-28T10:40")).unwrap();
    assert_eq!(html.matches("class=\"pet-frame\"").count(), 2);
    assert!(html.contains("data-cycle") && html.contains("<svg class=\"pet-sprite\""));
    // ...so the page doesn't redraw every minute, only when the state changes.
    let v = |t| app.page(at(&app, t)).version;
    assert_eq!(v("2026-11-28T10:40"), v("2026-11-28T10:41"));
    // It wakes up at 07:00: the page is told to redraw then.
    assert_eq!(
        app.page(at(&app, "2026-11-28T06:30")).next_change_epoch,
        at(&app, "2026-11-28T07:00").timestamp()
    );
}

#[tokio::test]
async fn unknown_companion_is_a_clear_error() {
    let text = starter::starter_config("UTC").replace("companion: pig", "companion: dragon");
    assert!(text.contains("companion: dragon"));
    let cfg = Config::parse(&text, Path::new(".")).unwrap();
    let err = App::new(cfg, None).err().unwrap().to_string();
    assert!(
        err.contains("isn't available yet (available: pig)"),
        "{err}"
    );
}

#[tokio::test]
async fn custom_templates_and_css_from_the_config() {
    let cfg = demo_config(
        r#"
  - type: push
    id: note
    templates:
      main: '<div class="mynote">{{ p.value|upper }}</div>'
    css: ".mynote { font-size: 3rem }"
css: "body { font-family: serif }"
"#,
    );
    let mut cfg = cfg;
    // A bare id in the layout means the integration's main panel.
    cfg.layout.hero = vec!["note".into()];
    let app = App::new(cfg, None).unwrap();
    let html = app.html(at(&app, "2026-11-17T10:40")).unwrap();
    assert!(
        html.contains(r#"<div class="mynote">PUSHED TEXT APPEARS HERE</div>"#),
        "custom template not used"
    );
    assert!(
        html.contains(".mynote { font-size: 3rem }")
            && html.contains("body { font-family: serif }")
    );
    let page = app.page(at(&app, "2026-11-17T10:40"));
    assert!(
        page.regions["hero"]
            .iter()
            .any(|p| p.id == "note.main" && p.custom)
    );
}

#[tokio::test]
async fn broken_custom_templates_are_refused_when_saving() {
    let dir = std::env::temp_dir().join(format!("glance-tpl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    let good = starter::starter_config("Europe/London");
    std::fs::write(&path, &good).unwrap();
    let app = App::new(Config::load(&path).unwrap(), Some(path.clone())).unwrap();
    let bad = format!(
        "{good}\n  - type: push\n    id: note\n    templates:\n      main: '{{{{ p.value '\n"
    );
    let err = format!("{:#}", app.apply_config_text(&bad).unwrap_err());
    assert!(err.contains("template for note.main"), "{err}");
    let bad_css = format!("{good}\ncss: '</style><script>x</script>'\n");
    assert!(app.apply_config_text(&bad_css).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        good,
        "config must not be saved"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn every_recipe_builds_and_renders() {
    // Recipes that need a key read it from the environment.
    // SAFETY: no other test reads these variables.
    unsafe {
        std::env::set_var("FINNHUB_TOKEN", "test");
        std::env::set_var("HA_TOKEN", "test");
    }
    use glance::core::recipes;
    let mut text = starter::starter_config("Europe/London");
    for r in recipes::all() {
        text = recipes::add_to(&text, &r).unwrap_or_else(|e| panic!("{}: {e:#}", r.name));
        let cfg =
            Config::parse(&text, Path::new(".")).unwrap_or_else(|e| panic!("{}: {e:#}", r.name));
        let app = App::new(cfg, None).unwrap_or_else(|e| panic!("{}: {e:#}", r.name));
        let html = app.html(at(&app, "2026-11-17T10:40")).unwrap();
        assert!(!html.contains("failed to render"), "{}", r.name);
        let placed = app.page(at(&app, "2026-11-17T10:40"));
        assert!(
            placed.regions[r.place.as_str()]
                .iter()
                .any(|p| p.id.starts_with(&format!("{}.", r.ids[0]))),
            "{}: panel not placed",
            r.name
        );
    }
    assert_eq!(recipes::all().len(), recipes::FILES.len());
}
