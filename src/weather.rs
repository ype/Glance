//! Weather from Open-Meteo (free, no API key).

use chrono::{DateTime, NaiveDateTime};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::config::Units;
use crate::ical::localize;

#[derive(Debug, Clone, Serialize)]
pub struct Hour {
    pub time: DateTime<Tz>,
    pub temp: f64,
    pub precip_prob: u8,
    pub code: u8,
    pub is_day: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Day {
    pub max: f64,
    pub min: f64,
    pub precip_prob: u8,
    pub code: u8,
    pub sunrise: Option<DateTime<Tz>>,
    pub sunset: Option<DateTime<Tz>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Weather {
    pub temp: f64,
    pub feels_like: f64,
    pub code: u8,
    pub is_day: bool,
    pub wind: f64,
    pub today: Day,
    pub tomorrow: Option<Day>,
    pub hourly: Vec<Hour>,
}

/// WMO weather code → (label, icon name). Icons are drawn in the template.
pub fn describe(code: u8, is_day: bool) -> (&'static str, &'static str) {
    let (label, icon) = match code {
        0 => ("Clear", "clear"),
        1 => ("Mostly clear", "clear"),
        2 => ("Partly cloudy", "partly"),
        3 => ("Overcast", "cloud"),
        45 => ("Fog", "fog"),
        48 => ("Freezing fog", "fog"),
        51 | 53 => ("Drizzle", "rain"),
        55 => ("Heavy drizzle", "rain"),
        56 | 57 => ("Freezing drizzle", "rain"),
        61 => ("Light rain", "rain"),
        63 => ("Rain", "rain"),
        65 => ("Heavy rain", "rain"),
        66 | 67 => ("Freezing rain", "rain"),
        71 => ("Light snow", "snow"),
        73 => ("Snow", "snow"),
        75 => ("Heavy snow", "snow"),
        77 => ("Snow grains", "snow"),
        80 => ("Light showers", "rain"),
        81 => ("Showers", "rain"),
        82 => ("Heavy showers", "rain"),
        85 | 86 => ("Snow showers", "snow"),
        95 => ("Thunderstorm", "storm"),
        96 | 99 => ("Thunderstorm & hail", "storm"),
        _ => ("—", "cloud"),
    };
    let icon = match (icon, is_day) {
        ("clear", false) => "night",
        ("partly", false) => "partly-night",
        (i, _) => i,
    };
    (label, icon)
}

pub fn url(lat: f64, lon: f64, timezone: &str, units: Units) -> String {
    let mut u = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&timezone={tz}&forecast_days=3\
         &current=temperature_2m,apparent_temperature,weather_code,is_day,wind_speed_10m\
         &hourly=temperature_2m,precipitation_probability,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset",
        tz = timezone.replace('/', "%2F"),
    );
    if units == Units::Imperial {
        u.push_str("&temperature_unit=fahrenheit&wind_speed_unit=mph");
    }
    u
}

#[derive(Deserialize)]
struct Payload {
    current: Current,
    hourly: Hourly,
    daily: Daily,
}
#[derive(Deserialize)]
struct Current {
    temperature_2m: f64,
    apparent_temperature: f64,
    weather_code: u8,
    is_day: u8,
    wind_speed_10m: f64,
}
#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    precipitation_probability: Vec<Option<u8>>,
    weather_code: Vec<Option<u8>>,
    is_day: Vec<Option<u8>>,
}
#[derive(Deserialize)]
struct Daily {
    weather_code: Vec<Option<u8>>,
    temperature_2m_max: Vec<Option<f64>>,
    temperature_2m_min: Vec<Option<f64>>,
    precipitation_probability_max: Vec<Option<u8>>,
    sunrise: Vec<String>,
    sunset: Vec<String>,
}

fn local(tz: &Tz, s: &str) -> Option<DateTime<Tz>> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .ok()
        .map(|n| localize(tz, n))
}

pub fn parse(json: &str, tz: &Tz) -> anyhow::Result<Weather> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    if v.get("error").and_then(|e| e.as_bool()) == Some(true) {
        anyhow::bail!(
            "Open-Meteo: {}",
            v.get("reason").and_then(|r| r.as_str()).unwrap_or("error")
        );
    }
    let p: Payload = serde_json::from_value(v)?;
    let day = |i: usize| -> Option<Day> {
        Some(Day {
            max: (*p.daily.temperature_2m_max.get(i)?)?,
            min: (*p.daily.temperature_2m_min.get(i)?)?,
            precip_prob: p
                .daily
                .precipitation_probability_max
                .get(i)
                .copied()
                .flatten()
                .unwrap_or(0),
            code: p.daily.weather_code.get(i).copied().flatten().unwrap_or(3),
            sunrise: p.daily.sunrise.get(i).and_then(|s| local(tz, s)),
            sunset: p.daily.sunset.get(i).and_then(|s| local(tz, s)),
        })
    };
    let h = &p.hourly;
    let hourly = (0..h.time.len())
        .filter_map(|i| {
            Some(Hour {
                time: local(tz, &h.time[i])?,
                temp: (*h.temperature_2m.get(i)?)?,
                precip_prob: h
                    .precipitation_probability
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(0),
                code: h.weather_code.get(i).copied().flatten().unwrap_or(3),
                is_day: h.is_day.get(i).copied().flatten().unwrap_or(1) == 1,
            })
        })
        .collect();
    Ok(Weather {
        temp: p.current.temperature_2m,
        feels_like: p.current.apparent_temperature,
        code: p.current.weather_code,
        is_day: p.current.is_day == 1,
        wind: p.current.wind_speed_10m,
        today: day(0).ok_or_else(|| anyhow::anyhow!("no daily forecast"))?,
        tomorrow: day(1),
        hourly,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_meteo_payload() {
        let json = r#"{
          "current": {"temperature_2m": 7.4, "apparent_temperature": 4.1, "weather_code": 61, "is_day": 1, "wind_speed_10m": 14.2},
          "hourly": {"time": ["2026-11-17T00:00","2026-11-17T01:00"], "temperature_2m": [5.0, null],
                     "precipitation_probability": [10, 20], "weather_code": [3, 3], "is_day": [0, 0]},
          "daily": {"time": ["2026-11-17","2026-11-18"], "weather_code": [61, 2], "temperature_2m_max": [9.1, 8.0],
                    "temperature_2m_min": [3.2, 1.0], "precipitation_probability_max": [80, null],
                    "sunrise": ["2026-11-17T07:31","2026-11-18T07:33"], "sunset": ["2026-11-17T16:08","2026-11-18T16:07"]}
        }"#;
        let w = parse(json, &chrono_tz::Europe::London).unwrap();
        assert_eq!(w.hourly.len(), 1);
        assert_eq!(w.today.precip_prob, 80);
        assert_eq!(w.tomorrow.unwrap().precip_prob, 0);
        assert_eq!(w.today.sunset.unwrap().format("%H:%M").to_string(), "16:08");
        assert_eq!(describe(0, false).1, "night");
    }

    #[test]
    fn surfaces_api_errors() {
        let e = parse(
            r#"{"error": true, "reason": "Daily API request limit exceeded"}"#,
            &chrono_tz::UTC,
        );
        assert!(e.unwrap_err().to_string().contains("limit exceeded"));
    }
}
