//! First-run config, written when no config file exists yet (always the case
//! on a fresh Android install).

use rand::RngExt;

pub fn starter_config(timezone: &str) -> String {
    let token: String = rand::rng()
        .sample_iter(rand::distr::Alphanumeric)
        .take(24)
        .map(char::from)
        .collect();
    format!(
        r#"# Glance settings. Saved changes apply immediately.
# Remove `demo: true` once your integrations are set up.
demo: true

timezone: {timezone}
clock_24h: true
units: metric            # metric | imperial
place: ""                # shown next to the date

# Listen on all interfaces so you can edit this file from a computer on the
# same network; the settings page shows the address. Other machines need
# the token below.
listen: 0.0.0.0:8080
token: {token}

# The kind of screen. Unset: the app guesses from the device (Boox and other
# e-ink tablets: eink; colour e-ink models: color-eink; others: color).
# display:
#   screen: eink         # eink | color-eink | color
#   theme: auto          # light | dark | auto (dark 21:00–07:00; colour screens only)

# Which panel goes where. Each entry is <integration id>.<panel>.
layout:
  header: [weather.now]
  hero: [calendar.focus]
  timeline: [calendar.daybar]
  main: [calendar.agenda]
  side: [tasks.list, calendar.tomorrow, weather.tomorrow]
  strip: [weather.hourly]

# A weekend view without work: uncomment, and match the feed name below.
# views:
#   - name: Weekend
#     when:
#       - days: [fri]
#         from: "18:00"
#       - days: [sat, sun]
#     hide:
#       calendar: [Work]

integrations:
  - type: calendar
    companion: pig           # a little pig that walks along the day bar
    feeds: []
    # feeds:
    #   - name: Personal
    #     url: https://calendar.google.com/calendar/ical/.../basic.ics
    #     color: green     # on colour screens

  - type: weather
    latitude: 51.5072
    longitude: -0.1276

  # Apple Reminders from your iPhone: see "iOS Reminders" in the README,
  # then put reminders.list in the layout (e.g. side: [reminders.list]).
  # - type: reminders

  - type: tasks
    items:
      - "! Set up my calendars on the settings page"
      - Remove demo mode
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_is_valid() {
        let text = starter_config("Europe/Berlin");
        let cfg = crate::core::config::Config::parse(&text, std::path::Path::new(".")).unwrap();
        assert!(cfg.demo);
        assert_eq!(cfg.token.as_ref().unwrap().len(), 24);
        for ic in &cfg.integrations {
            let reg = crate::core::app::registry()
                .iter()
                .find(|r| r.kind == ic.kind)
                .unwrap();
            (reg.build)(ic.id().into(), ic.settings_value(), &cfg).unwrap();
        }
    }
}
