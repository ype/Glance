//! A little pixel-art companion that lives on the day bar: it walks along
//! with the time, sits in meetings, sleeps at night, and bounces with a heart
//! when you're done for the day.
//!
//! E-ink friendly: each state has two frames that swap once a minute, when
//! the clock updates anyway (`data-cycle` in the page). Panel data only
//! changes when the state does.
//!
//! Sprites are ASCII pixel art: `#` black, `+` light grey, `o` mid grey,
//! `.` transparent. To add an animal, draw its eight frames and add it to
//! `frames_for`.

use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

use super::Event;
use crate::core::prelude::*;

/// `companion: pig`, or the long form with wake/sleep times.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum CompanionSpec {
    Animal(String),
    Full(CompanionConfig),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionConfig {
    pub animal: String,
    /// Asleep before this time…
    #[serde(default = "default_wakes")]
    pub wakes: String,
    /// …and from this time.
    #[serde(default = "default_sleeps")]
    pub sleeps: String,
}

fn default_wakes() -> String {
    "07:00".into()
}
fn default_sleeps() -> String {
    "22:00".into()
}

pub const ANIMALS: &[&str] = &["pig"];

#[derive(Debug, Clone)]
pub struct Companion {
    pub animal: String,
    wakes: NaiveTime,
    sleeps: NaiveTime,
}

impl Companion {
    pub fn new(spec: &CompanionSpec) -> anyhow::Result<Self> {
        let cfg = match spec {
            CompanionSpec::Animal(a) => CompanionConfig {
                animal: a.clone(),
                wakes: default_wakes(),
                sleeps: default_sleeps(),
            },
            CompanionSpec::Full(c) => c.clone(),
        };
        let animal = cfg.animal.trim().to_lowercase();
        anyhow::ensure!(
            ANIMALS.contains(&animal.as_str()),
            "companion {:?} isn't available yet (available: {})",
            cfg.animal,
            ANIMALS.join(", ")
        );
        let t = |s: &str| {
            NaiveTime::parse_from_str(s.trim(), "%H:%M")
                .map_err(|_| anyhow::anyhow!("companion time {s:?} should look like \"07:00\""))
        };
        Ok(Self {
            animal,
            wakes: t(&cfg.wakes)?,
            sleeps: t(&cfg.sleeps)?,
        })
    }

    /// The companion's state now, and when it next changes because of the
    /// time of day (event boundaries are handled by the day bar already).
    pub fn state(
        &self,
        now: DateTime<Tz>,
        today_timed: &[&Event],
    ) -> (State, Option<DateTime<Tz>>) {
        let today = day_start(now);
        let at = |t: NaiveTime| localize(&now.timezone(), today.date_naive().and_time(t));
        let (wake, sleep) = (at(self.wakes), at(self.sleeps));
        let next = [wake, sleep, next_day(now)]
            .into_iter()
            .filter(|t| *t > now)
            .min();
        let state = if now < wake || now >= sleep {
            State::Sleep
        } else if today_timed.iter().any(|e| e.start <= now && now < e.end) {
            State::Meeting
        } else if !today_timed.is_empty() && today_timed.iter().all(|e| e.end <= now) {
            State::Done
        } else {
            State::Walk
        };
        (state, next)
    }

    pub fn view(&self, state: State) -> CompanionView {
        let (a, b) = frames_for(&self.animal, state);
        CompanionView {
            animal: self.animal.clone(),
            state: state.name(),
            frames: vec![svg(a), svg(b)],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Walk,
    Meeting,
    Sleep,
    Done,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Walk => "walk",
            State::Meeting => "meeting",
            State::Sleep => "sleep",
            State::Done => "done",
        }
    }
}

/// What the day bar template needs.
#[derive(Debug, Clone, Serialize)]
pub struct CompanionView {
    pub animal: String,
    pub state: &'static str,
    /// Two SVG frames, swapped once a minute.
    pub frames: Vec<String>,
}

fn frames_for(_animal: &str, state: State) -> (&'static str, &'static str) {
    // Only the pig so far.
    match state {
        State::Walk => (WALK_A, WALK_B),
        State::Meeting => (MEETING_A, MEETING_B),
        State::Sleep => (SLEEP_A, SLEEP_B),
        State::Done => (HAPPY_A, HAPPY_B),
    }
}

/// ASCII pixel art → a crisp SVG, one rect per horizontal run of a colour.
pub fn svg(art: &str) -> String {
    let rows: Vec<&str> = art.trim_matches('\n').lines().collect();
    let w = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut out = format!(
        r#"<svg class="pet-sprite" viewBox="0 0 {w} {h}" shape-rendering="crispEdges" aria-hidden="true">"#,
        h = rows.len()
    );
    for (y, row) in rows.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut x = 0;
        while x < bytes.len() {
            let c = bytes[x];
            // The fill is the e-ink look; the class lets colour themes recolour it.
            let (fill, class) = match c {
                b'#' => ("#000", "px-d"),
                b'+' => ("#d2d2d2", "px-l"),
                b'o' => ("#8c8c8c", "px-m"),
                _ => {
                    x += 1;
                    continue;
                }
            };
            let start = x;
            while x < bytes.len() && bytes[x] == c {
                x += 1;
            }
            out.push_str(&format!(
                r#"<rect x="{start}" y="{y}" width="{}" height="1" fill="{fill}" class="{class}"/>"#,
                x - start
            ));
        }
    }
    out.push_str("</svg>");
    out
}

// ---------------------------------------------------------------------------
// The pig. 28 × 21 pixels, facing right (forward in time).

const WALK_A: &str = r"
............................
............................
............................
............................
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#+++++++++++++#+++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......##+#######+##........
.......##.........##........
.......##.........##........
";

const WALK_B: &str = r"
............................
............................
............................
............................
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#+++++++++++++#+++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
......#+#########+#.#.......
.....##..##.....##..##......
.....#....##...##....#......
";

const MEETING_A: &str = r"
....................#######.
....................#.#.#.#.
....................#######.
.......................#....
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#+++++++++++++#+++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......############.........
............................
............................
";

const MEETING_B: &str = r"
....................#######.
....................#.....#.
....................#######.
.......................#....
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#+++++++++++++#+++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......############.........
............................
............................
";

const SLEEP_A: &str = r"
............................
.....................###....
......................#.....
.....................###....
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#++++++++++++###++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......############.........
............................
............................
";

const SLEEP_B: &str = r"
......................####..
........................#...
..................###..#....
...................#..####..
..................###.......
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#+++++++++++++++++#....
#.#.#++++++++++++###++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......############.........
............................
............................
";

const HAPPY_A: &str = r"
.........##.##..............
........#######.............
........#######...##........
.........#####...#oo#.......
..........###....#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#++++++++++++#++++#....
#.#.#++++++++++++#+#++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
......#+#########+#.#.......
.....##..##.....##..##......
.....#....##...##....#......
............................
............................
";

const HAPPY_B: &str = r"
....##.##...................
....#####...................
.....###....................
......#.....................
..................##........
.................#oo#.......
.................#ooo#......
.......#########.#oooo#.....
.##...#+++++++++##++++##....
#..#.#++++++++++++#++++#....
#.#.#++++++++++++#+#++++#...
.#.#++++++++++++++++++#####.
...#+++++++++++++++++#ooooo#
...#+++++++++++++++++#o#o#o#
...#+++++++++++++++++#o#o#o#
....#++++++++++++++++#ooooo#
.....#++++++++++++++++#####.
......##++++++++++++##......
.......##+#######+##........
.......##.........##........
.......##.........##........
";

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const TZ: Tz = chrono_tz::Europe::London;

    fn at(h: u32, m: u32) -> DateTime<Tz> {
        TZ.with_ymd_and_hms(2026, 11, 27, h, m, 0).unwrap()
    }
    fn ev(s: DateTime<Tz>, e: DateTime<Tz>) -> Event {
        Event {
            title: "x".into(),
            start: s,
            end: e,
            all_day: false,
            calendar: "C".into(),
            location: String::new(),
        }
    }

    #[test]
    fn states_through_the_day() {
        let pig = Companion::new(&CompanionSpec::Animal("Pig".into())).unwrap();
        let meeting = ev(at(10, 0), at(11, 0));
        let day = [&meeting];
        assert_eq!(pig.state(at(6, 30), &day), (State::Sleep, Some(at(7, 0))));
        assert_eq!(pig.state(at(9, 0), &day).0, State::Walk);
        assert_eq!(pig.state(at(10, 30), &day).0, State::Meeting);
        assert_eq!(pig.state(at(12, 0), &day), (State::Done, Some(at(22, 0))));
        assert_eq!(pig.state(at(22, 0), &day).0, State::Sleep);
        // No events at all: just pottering about.
        assert_eq!(pig.state(at(12, 0), &[]).0, State::Walk);
    }

    #[test]
    fn config_forms_and_errors() {
        let full: CompanionSpec =
            serde_yaml::from_str("{animal: pig, wakes: \"06:30\", sleeps: \"23:00\"}").unwrap();
        let pig = Companion::new(&full).unwrap();
        assert_eq!(pig.state(at(6, 45), &[]).0, State::Walk);
        let err = Companion::new(&CompanionSpec::Animal("dragon".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("available: pig"), "{err}");
        let bad: CompanionSpec = serde_yaml::from_str("{animal: pig, wakes: \"7am\"}").unwrap();
        assert!(Companion::new(&bad).is_err());
    }

    #[test]
    fn every_frame_is_well_formed() {
        for art in [
            WALK_A, WALK_B, MEETING_A, MEETING_B, SLEEP_A, SLEEP_B, HAPPY_A, HAPPY_B,
        ] {
            let rows: Vec<&str> = art.trim_matches('\n').lines().collect();
            assert_eq!(rows.len(), 21);
            assert!(
                rows.iter()
                    .all(|r| r.len() == 28 && r.chars().all(|c| "#+o.".contains(c)))
            );
            let s = svg(art);
            assert!(s.starts_with("<svg") && s.ends_with("</svg>") && s.contains("<rect"));
        }
    }
}
