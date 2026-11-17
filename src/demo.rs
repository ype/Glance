//! Made-up but realistic data, for previewing the layout without any config.

use chrono::{DateTime, Duration, NaiveTime, Timelike};
use chrono_tz::Tz;

use crate::ical::{Event, localize};
use crate::tasks::Task;
use crate::weather::{Day, Hour, Weather};

fn at(day: DateTime<Tz>, h: u32, m: u32) -> DateTime<Tz> {
    localize(
        &day.timezone(),
        day.date_naive()
            .and_time(NaiveTime::from_hms_opt(h, m, 0).unwrap()),
    )
}

fn ev(title: &str, s: DateTime<Tz>, e: DateTime<Tz>, cal: &str, loc: &str) -> Event {
    Event {
        title: title.into(),
        start: s,
        end: e,
        all_day: false,
        calendar: cal.into(),
        location: loc.into(),
    }
}

pub fn events(now: DateTime<Tz>) -> Vec<Event> {
    let d = now;
    let t = now + Duration::days(1);
    let midnight = |x: DateTime<Tz>| at(x, 0, 0);
    vec![
        Event {
            title: "Mum's birthday".into(),
            start: midnight(d),
            end: midnight(t),
            all_day: true,
            calendar: "Personal".into(),
            location: String::new(),
        },
        ev("Gym", at(d, 7, 0), at(d, 8, 0), "Personal", "PureGym"),
        ev("Team standup", at(d, 9, 30), at(d, 9, 45), "Work", ""),
        ev(
            "Design review: onboarding v2",
            at(d, 10, 0),
            at(d, 11, 0),
            "Work",
            "Room 4.12",
        ),
        ev("1:1 with Priya", at(d, 11, 30), at(d, 12, 0), "Work", ""),
        ev(
            "Lunch with Sam",
            at(d, 12, 30),
            at(d, 13, 30),
            "Personal",
            "Dishoom",
        ),
        ev(
            "Focus: Q4 planning doc",
            at(d, 14, 0),
            at(d, 16, 0),
            "Work",
            "",
        ),
        ev(
            "Dentist",
            at(d, 17, 15),
            at(d, 17, 45),
            "Personal",
            "Harley St",
        ),
        ev(
            "Climbing",
            at(d, 19, 0),
            at(d, 21, 0),
            "Personal",
            "The Castle",
        ),
        ev("Team standup", at(t, 9, 30), at(t, 9, 45), "Work", ""),
        ev("Quarterly review", at(t, 11, 0), at(t, 12, 30), "Work", ""),
        ev(
            "Pick up dry cleaning",
            at(t, 18, 0),
            at(t, 18, 15),
            "Personal",
            "",
        ),
    ]
}

pub fn weather(now: DateTime<Tz>) -> Weather {
    let base = at(now, 0, 0);
    let hourly = (0..48)
        .map(|i| {
            let t = base + Duration::hours(i);
            let h = t.hour() as f64;
            let temp =
                6.0 + 5.0 * (-((h - 14.0) / 5.0).powi(2)).exp() - if i >= 24 { 1.5 } else { 0.0 };
            let rainy = (15..19).contains(&t.hour()) && i < 24;
            Hour {
                time: t,
                temp,
                precip_prob: if rainy {
                    70
                } else if t.hour() > 12 && i < 24 {
                    20
                } else {
                    0
                },
                code: if rainy {
                    61
                } else if t.hour() < 11 {
                    2
                } else {
                    3
                },
                is_day: (7..17).contains(&t.hour()),
            }
        })
        .collect();
    Weather {
        temp: 9.4,
        feels_like: 6.8,
        code: 2,
        is_day: (7..17).contains(&now.hour()),
        wind: 18.0,
        today: Day {
            max: 11.2,
            min: 4.1,
            precip_prob: 70,
            code: 61,
            sunrise: Some(at(now, 7, 21)),
            sunset: Some(at(now, 16, 6)),
        },
        tomorrow: Some(Day {
            max: 9.0,
            min: 2.6,
            precip_prob: 10,
            code: 2,
            sunrise: None,
            sunset: None,
        }),
        hourly,
    }
}

pub fn tasks() -> Vec<Task> {
    crate::tasks::parse(
        "- [ ] ! Book flights for December\n\
         - [ ] Reply to landlord about boiler\n\
         - [ ] Send Priya the planning doc draft\n\
         - [x] Pay council tax\n\
         - [ ] Order birthday flowers\n\
         - [ ] Renew car insurance\n",
    )
}
