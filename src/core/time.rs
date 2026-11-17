//! Time helpers shared by integrations.

use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use chrono_tz::Tz;

/// Local wall time → instant, tolerating DST gaps and overlaps.
pub fn localize(tz: &Tz, ndt: NaiveDateTime) -> DateTime<Tz> {
    tz.from_local_datetime(&ndt)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(ndt + Duration::hours(1)))
                .earliest()
        })
        .unwrap_or_else(|| tz.from_utc_datetime(&ndt))
}

/// Local midnight at the start of `t`'s day.
pub fn day_start(t: DateTime<Tz>) -> DateTime<Tz> {
    localize(&t.timezone(), t.date_naive().and_time(NaiveTime::MIN))
}

/// Local midnight at the start of the next day.
pub fn next_day(t: DateTime<Tz>) -> DateTime<Tz> {
    day_start(day_start(t) + Duration::hours(36))
}

pub fn fmt_time(t: DateTime<Tz>, h24: bool) -> String {
    if h24 {
        t.format("%H:%M").to_string()
    } else {
        let (pm, h) = t.hour12();
        let ampm = if pm { "pm" } else { "am" };
        if t.minute() == 0 {
            format!("{h}{ampm}")
        } else {
            format!("{h}:{:02}{ampm}", t.minute())
        }
    }
}

pub fn fmt_duration(d: Duration) -> String {
    let m = d.num_minutes().max(0);
    match (m / 60, m % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let t = chrono_tz::Europe::London
            .with_ymd_and_hms(2026, 11, 17, 13, 5, 0)
            .unwrap();
        assert_eq!(fmt_time(t, true), "13:05");
        assert_eq!(fmt_time(t, false), "1:05pm");
        assert_eq!(fmt_duration(Duration::minutes(135)), "2h 15m");
        assert_eq!(next_day(t).format("%d %H").to_string(), "18 00");
    }

    #[test]
    fn dst_gap_is_tolerated() {
        // 01:30 doesn't exist in London on 2026-03-29.
        let ndt = chrono::NaiveDate::from_ymd_opt(2026, 3, 29)
            .unwrap()
            .and_hms_opt(1, 30, 0)
            .unwrap();
        assert_eq!(
            localize(&chrono_tz::Europe::London, ndt)
                .format("%H:%M")
                .to_string(),
            "02:30"
        );
    }
}
