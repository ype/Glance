//! Minimal iCalendar (RFC 5545) reader: enough to turn the "secret iCal address"
//! feeds from Google / Outlook / iCloud / Fastmail into a list of events for a
//! given window, including recurring events, exceptions and moved instances.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use rrule::{RRule, RRuleSet, Unvalidated};
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct Prop {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A raw VEVENT: just its properties, in file order.
#[derive(Debug, Clone, Default)]
pub struct VEvent {
    pub props: Vec<Prop>,
}

impl VEvent {
    fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }
    fn text(&self, name: &str) -> String {
        self.get(name)
            .map(|p| unescape(&p.value))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Event {
    pub title: String,
    /// For all-day events: local midnight of the first day.
    pub start: DateTime<Tz>,
    /// Exclusive. For all-day events: local midnight after the last day.
    pub end: DateTime<Tz>,
    pub all_day: bool,
    pub calendar: String,
    pub location: String,
}

impl Event {
    pub fn overlaps(&self, start: DateTime<Tz>, end: DateTime<Tz>) -> bool {
        self.start < end && self.end > start
    }
}

// ---------------------------------------------------------------------------
// Parsing

fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t'))
            && let Some(last) = lines.last_mut()
        {
            last.push_str(rest);
            continue;
        }
        if !line.is_empty() {
            lines.push(line.to_string());
        }
    }
    lines
}

fn parse_line(line: &str) -> Option<Prop> {
    // Split "NAME;P=V;P2="x:y":value" at the first ':' outside quotes.
    let mut in_quotes = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);

    let mut parts = Vec::new();
    let mut cur = String::new();
    in_quotes = false;
    for c in head.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    parts.push(cur);
    let mut parts = parts.into_iter();
    let name = parts.next()?.to_ascii_uppercase();
    let params = parts
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.to_ascii_uppercase(), v.to_string()))
        })
        .collect();
    Some(Prop {
        name,
        params,
        value: value.to_string(),
    })
}

/// Returns the top-level VEVENTs of a calendar (nested VALARMs are skipped).
pub fn parse_calendar(text: &str) -> Vec<VEvent> {
    let mut events = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<VEvent> = None;
    for line in unfold(text) {
        let Some(prop) = parse_line(&line) else {
            continue;
        };
        match prop.name.as_str() {
            "BEGIN" => {
                let comp = prop.value.trim().to_ascii_uppercase();
                if comp == "VEVENT" && stack.last().map(String::as_str) == Some("VCALENDAR") {
                    current = Some(VEvent::default());
                }
                stack.push(comp);
            }
            "END" => {
                let comp = prop.value.trim().to_ascii_uppercase();
                if comp == "VEVENT"
                    && stack.len() == 2
                    && let Some(ev) = current.take()
                {
                    events.push(ev);
                }
                stack.pop();
            }
            _ => {
                if stack.last().map(String::as_str) == Some("VEVENT")
                    && let Some(ev) = current.as_mut()
                {
                    ev.props.push(prop);
                }
            }
        }
    }
    events
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push(' '),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// Dates & times

/// Resolves a TZID parameter. Handles IANA names, Outlook's Windows zone names
/// for the most common zones, and "/mozilla.org/..."-style prefixes.
pub fn resolve_tzid(tzid: &str) -> Option<Tz> {
    let tzid = tzid.trim().trim_matches('"');
    if let Ok(tz) = tzid.parse::<Tz>() {
        return Some(tz);
    }
    // e.g. "/mozilla.org/20050126_1/Europe/Berlin" → try every suffix
    let segs: Vec<&str> = tzid.split('/').collect();
    for i in 1..segs.len() {
        if let Ok(tz) = segs[i..].join("/").parse::<Tz>() {
            return Some(tz);
        }
    }
    let iana = match tzid {
        "UTC" | "GMT" | "Coordinated Universal Time" => "UTC",
        "GMT Standard Time" => "Europe/London",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Central European Standard Time" => "Europe/Warsaw",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "FLE Standard Time" => "Europe/Helsinki",
        "GTB Standard Time" => "Europe/Bucharest",
        "Russian Standard Time" => "Europe/Moscow",
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "US Mountain Standard Time" => "America/Phoenix",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Alaskan Standard Time" => "America/Anchorage",
        "Hawaiian Standard Time" => "Pacific/Honolulu",
        "Atlantic Standard Time" => "America/Halifax",
        "E. South America Standard Time" => "America/Sao_Paulo",
        "India Standard Time" => "Asia/Kolkata",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "Singapore Standard Time" => "Asia/Singapore",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "New Zealand Standard Time" => "Pacific/Auckland",
        "Israel Standard Time" => "Asia/Jerusalem",
        "Arabian Standard Time" => "Asia/Dubai",
        _ => return None,
    };
    iana.parse().ok()
}

/// Local wall time → instant, tolerating DST gaps/overlaps.
pub fn localize(tz: &Tz, ndt: NaiveDateTime) -> DateTime<Tz> {
    tz.from_local_datetime(&ndt)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(ndt + Duration::hours(1)))
                .earliest()
        })
        .unwrap_or_else(|| tz.from_utc_datetime(&ndt))
}

#[derive(Debug, Clone, Copy)]
struct ParsedTime {
    /// In the zone the event was authored in (for correct recurrence across DST).
    at: DateTime<Tz>,
    all_day: bool,
}

fn parse_value(value: &str, tzid: Option<&str>, default_tz: &Tz) -> Option<ParsedTime> {
    let v = value.trim();
    if v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return Some(ParsedTime {
            at: localize(default_tz, d.and_time(NaiveTime::MIN)),
            all_day: true,
        });
    }
    if let Some(utc) = v.strip_suffix('Z') {
        let ndt = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        return Some(ParsedTime {
            at: Tz::UTC.from_utc_datetime(&ndt),
            all_day: false,
        });
    }
    let ndt = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
    let tz = tzid.and_then(resolve_tzid).unwrap_or(*default_tz);
    Some(ParsedTime {
        at: localize(&tz, ndt),
        all_day: false,
    })
}

fn parse_prop_time(p: &Prop, default_tz: &Tz) -> Option<ParsedTime> {
    parse_value(&p.value, p.param("TZID"), default_tz)
}

/// ISO 8601 / RFC 5545 duration, e.g. "PT1H30M", "P1D", "-PT15M", "P2W".
pub fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim();
    let (neg, s) = match s.chars().next()? {
        '-' => (true, &s[1..]),
        '+' => (false, &s[1..]),
        _ => (false, s),
    };
    let s = s.strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut num = String::new();
    for c in s.chars() {
        match c {
            '0'..='9' => num.push(c),
            'T' => {}
            'W' | 'D' | 'H' | 'M' | 'S' => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += match c {
                    'W' => Duration::weeks(n),
                    'D' => Duration::days(n),
                    'H' => Duration::hours(n),
                    'M' => Duration::minutes(n),
                    _ => Duration::seconds(n),
                };
            }
            _ => return None,
        }
    }
    Some(if neg { -total } else { total })
}

// ---------------------------------------------------------------------------
// Expansion

/// Expands a calendar's events into concrete occurrences overlapping
/// `[win_start, win_end)`, converted to the dashboard timezone `tz`.
pub fn expand(
    vevents: &[VEvent],
    calendar: &str,
    tz: &Tz,
    win_start: DateTime<Tz>,
    win_end: DateTime<Tz>,
) -> Vec<Event> {
    // Moved/edited single instances of a series: UID → set of original start instants.
    let mut overridden: HashMap<String, HashSet<i64>> = HashMap::new();
    for ev in vevents {
        if let Some(rid) = ev.get("RECURRENCE-ID").and_then(|p| parse_prop_time(p, tz)) {
            overridden
                .entry(ev.text("UID"))
                .or_default()
                .insert(rid.at.timestamp());
        }
    }

    let mut out = Vec::new();
    for ev in vevents {
        if ev.text("STATUS").eq_ignore_ascii_case("CANCELLED") {
            continue;
        }
        let Some(start) = ev.get("DTSTART").and_then(|p| parse_prop_time(p, tz)) else {
            continue;
        };
        let duration = if let Some(end) = ev.get("DTEND").and_then(|p| parse_prop_time(p, tz)) {
            end.at - start.at
        } else if let Some(d) = ev.get("DURATION").and_then(|p| parse_duration(&p.value)) {
            d
        } else if start.all_day {
            Duration::days(1)
        } else {
            Duration::zero()
        };
        let duration = duration.max(Duration::zero());

        let make = |at: DateTime<Tz>| {
            let (s, e) = if start.all_day {
                // Re-anchor all-day events on local midnight in the dashboard zone.
                let d0 = at.with_timezone(tz).date_naive();
                let days = (duration.num_hours() as f64 / 24.0).round().max(1.0) as i64;
                (
                    localize(tz, d0.and_time(NaiveTime::MIN)),
                    localize(tz, (d0 + Duration::days(days)).and_time(NaiveTime::MIN)),
                )
            } else {
                (at.with_timezone(tz), (at + duration).with_timezone(tz))
            };
            Event {
                title: Some(ev.text("SUMMARY"))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "(no title)".into()),
                start: s,
                end: e,
                all_day: start.all_day,
                calendar: calendar.to_string(),
                location: ev.text("LOCATION"),
            }
        };

        let rrules: Vec<&Prop> = ev.all("RRULE").collect();
        let is_override = ev.get("RECURRENCE-ID").is_some();
        if rrules.is_empty() || is_override {
            let e = make(start.at);
            if e.overlaps(win_start, win_end) {
                out.push(e);
            }
            continue;
        }

        let skip = overridden.get(&ev.text("UID"));
        match occurrences(ev, &rrules, start, duration, win_start, win_end) {
            Ok(times) => {
                for t in times {
                    if skip.is_some_and(|s| s.contains(&t.timestamp())) {
                        continue;
                    }
                    let e = make(t);
                    if e.overlaps(win_start, win_end) {
                        out.push(e);
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    "could not expand recurrence of {:?}: {err}",
                    ev.text("SUMMARY")
                );
                let e = make(start.at);
                if e.overlaps(win_start, win_end) {
                    out.push(e);
                }
            }
        }
    }
    out
}

fn occurrences(
    ev: &VEvent,
    rrules: &[&Prop],
    start: ParsedTime,
    duration: Duration,
    win_start: DateTime<Tz>,
    win_end: DateTime<Tz>,
) -> anyhow::Result<Vec<DateTime<Tz>>> {
    let rtz = rrule::Tz::Tz(start.at.timezone());
    let dtstart = start.at.with_timezone(&rtz);
    let mut set = RRuleSet::new(dtstart);
    let mut until_limit: Option<DateTime<Utc>> = None;

    for p in rrules {
        // UNTIL is applied by us: feeds mix UTC/local/date forms that the rrule
        // crate's strict validation rejects.
        let mut parts = Vec::new();
        for part in p.value.split(';') {
            match part.split_once('=') {
                Some((k, v)) if k.eq_ignore_ascii_case("UNTIL") => {
                    if let Some(u) = parse_value(v, None, &start.at.timezone()) {
                        let u = if u.all_day {
                            u.at + Duration::days(1) - Duration::seconds(1)
                        } else {
                            u.at
                        };
                        let u = u.with_timezone(&Utc);
                        until_limit = Some(until_limit.map_or(u, |x| x.max(u)));
                    }
                }
                _ => parts.push(part),
            }
        }
        let rule: RRule<Unvalidated> = parts.join(";").parse()?;
        set = set.rrule(rule.validate(dtstart)?);
    }
    for p in ev.all("EXDATE") {
        for v in p.value.split(',') {
            if let Some(t) = parse_value(v, p.param("TZID"), &start.at.timezone()) {
                set = set.exdate(t.at.with_timezone(&rtz));
            }
        }
    }
    for p in ev.all("RDATE") {
        for v in p.value.split(',') {
            if let Some(t) = parse_value(v, p.param("TZID"), &start.at.timezone()) {
                set = set.rdate(t.at.with_timezone(&rtz));
            }
        }
    }
    let after = (win_start - duration - Duration::days(1)).with_timezone(&rtz);
    let before = (win_end + Duration::days(1)).with_timezone(&rtz);
    let result = set.after(after).before(before).all(5000);
    Ok(result
        .dates
        .into_iter()
        .filter(|d| until_limit.is_none_or(|u| d.with_timezone(&Utc) <= u))
        .map(|d| d.with_timezone(&start.at.timezone()))
        .collect())
}

/// The same meeting often appears in several calendars (work + personal).
pub fn dedupe(mut events: Vec<Event>) -> Vec<Event> {
    events.sort_by(|a, b| (a.start, a.end, &a.title).cmp(&(b.start, b.end, &b.title)));
    let mut seen = HashSet::new();
    events.retain(|e| seen.insert((e.title.to_lowercase(), e.start, e.end)));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    const TZ: Tz = chrono_tz::Europe::Berlin;

    fn day(y: i32, m: u32, d: u32) -> DateTime<Tz> {
        localize(
            &TZ,
            NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_time(NaiveTime::MIN),
        )
    }

    fn run(ics: &str, y: i32, m: u32, d: u32) -> Vec<Event> {
        let evs = parse_calendar(ics);
        let mut out = expand(
            &evs,
            "Test",
            &TZ,
            day(y, m, d),
            day(y, m, d) + Duration::days(1),
        );
        out.sort_by_key(|e| e.start);
        out
    }

    const SAMPLE: &str = "BEGIN:VCALENDAR\r
VERSION:2.0\r
BEGIN:VEVENT\r
UID:standup\r
DTSTART;TZID=Europe/Berlin:20260105T093000\r
DTEND;TZID=Europe/Berlin:20260105T094500\r
RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20261231T225959Z\r
EXDATE;TZID=Europe/Berlin:20261118T093000\r
SUMMARY:Daily stand\r
 up\r
BEGIN:VALARM\r
ACTION:DISPLAY\r
SUMMARY:alarm should be ignored\r
END:VALARM\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:standup\r
RECURRENCE-ID;TZID=Europe/Berlin:20261119T093000\r
DTSTART;TZID=Europe/Berlin:20261119T110000\r
DTEND;TZID=Europe/Berlin:20261119T111500\r
SUMMARY:Daily standup (moved)\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:trip\r
DTSTART;VALUE=DATE:20261116\r
DTEND;VALUE=DATE:20261119\r
SUMMARY:Conference\\, Lisbon\r
LOCATION:Centro de Congressos\\nLisbon\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:utc\r
DTSTART:20261117T150000Z\r
DURATION:PT1H30M\r
SUMMARY:Call with NYC\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:cancelled\r
DTSTART:20261117T080000Z\r
DTEND:20261117T090000Z\r
STATUS:CANCELLED\r
SUMMARY:Nope\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:outlook\r
DTSTART;TZID=\"Pacific Standard Time\":20261117T080000\r
DTEND;TZID=\"Pacific Standard Time\":20261117T083000\r
SUMMARY:West coast sync\r
END:VEVENT\r
END:VCALENDAR\r
";

    #[test]
    fn expands_a_normal_day() {
        let evs = run(SAMPLE, 2026, 11, 17);
        let titles: Vec<_> = evs.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Conference, Lisbon",
                "Daily standup",
                "Call with NYC",
                "West coast sync"
            ]
        );
        let standup = &evs[1];
        assert_eq!(standup.start.format("%H:%M").to_string(), "09:30");
        assert_eq!(standup.end.format("%H:%M").to_string(), "09:45");
        assert_eq!(evs[2].start.format("%H:%M").to_string(), "16:00");
        assert_eq!(evs[2].end.format("%H:%M").to_string(), "17:30");
        assert_eq!(evs[3].start.format("%H:%M").to_string(), "17:00"); // 08:00 PST
        assert!(evs[0].all_day);
        assert_eq!(evs[0].location, "Centro de Congressos Lisbon");
    }

    #[test]
    fn honours_exdate_and_overrides() {
        let wed = run(SAMPLE, 2026, 11, 18);
        assert!(wed.iter().all(|e| e.title != "Daily standup"));
        let thu = run(SAMPLE, 2026, 11, 19);
        let su: Vec<_> = thu
            .iter()
            .filter(|e| e.title.starts_with("Daily standup"))
            .collect();
        assert_eq!(su.len(), 1);
        assert_eq!(su[0].title, "Daily standup (moved)");
        assert_eq!(su[0].start.format("%H:%M").to_string(), "11:00");
        // all-day DTEND is exclusive → conference not on the 19th
        assert!(thu.iter().all(|e| e.title != "Conference, Lisbon"));
    }

    #[test]
    fn recurrence_keeps_wall_time_across_dst() {
        // Created in summer time (CEST), still 09:30 local in winter (CET).
        let evs = run(SAMPLE, 2026, 11, 20);
        let su = evs.iter().find(|e| e.title == "Daily standup").unwrap();
        assert_eq!(su.start.format("%H:%M %Z").to_string(), "09:30 CET");
    }

    #[test]
    fn respects_until_and_weekends() {
        assert!(
            run(SAMPLE, 2026, 11, 21)
                .iter()
                .all(|e| e.title != "Daily standup")
        ); // Saturday
        assert!(run(SAMPLE, 2027, 1, 4).is_empty());
    }

    #[test]
    fn date_until_on_all_day_series() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:x\nDTSTART;VALUE=DATE:20261101\nRRULE:FREQ=DAILY;UNTIL=20261117\nSUMMARY:Holiday\nEND:VEVENT\nEND:VCALENDAR\n";
        assert_eq!(run(ics, 2026, 11, 17).len(), 1);
        assert!(run(ics, 2026, 11, 18).is_empty());
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(parse_duration("P1W"), Some(Duration::days(7)));
        assert_eq!(parse_duration("-P1DT2H"), Some(-Duration::hours(26)));
        assert_eq!(parse_duration("bogus"), None);
    }

    #[test]
    fn tzid_variants() {
        assert_eq!(
            resolve_tzid("/mozilla.org/20050126_1/Europe/Berlin"),
            Some(TZ)
        );
        assert_eq!(resolve_tzid("W. Europe Standard Time"), Some(TZ));
        assert_eq!(
            resolve_tzid("\"America/New_York\""),
            Some(chrono_tz::America::New_York)
        );
    }

    #[test]
    fn dedupes_across_calendars() {
        let e = run(SAMPLE, 2026, 11, 17);
        let mut both = e.clone();
        both.extend(e.clone());
        assert_eq!(dedupe(both).len(), e.len());
    }
}
