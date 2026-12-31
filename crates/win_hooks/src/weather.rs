//! Weather of the city the user chose, from open-meteo.com, which needs no
//! account. Nothing is asked unless the widget is on, and only the place is
//! sent.

use crate::{clock, http};
use serde::Deserialize;
use shell_core::config::Place;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

/// In degrees Celsius.
#[derive(Clone, PartialEq, Debug)]
pub struct Report {
    pub now: f32,
    /// As numbered by the World Meteorological Organization.
    pub code: u32,
    pub day: bool,
    /// Such as "08:38".
    pub sunrise: String,
    pub sunset: String,
    /// Today and the next ones.
    pub days: Vec<Day>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Day {
    /// Of the week, short.
    pub name: String,
    pub code: u32,
    pub high: f32,
    pub low: f32,
}

struct Known {
    place: Place,
    at: Instant,
    report: Option<Report>,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
static ASKING: AtomicBool = AtomicBool::new(false);

const FRESH: Duration = Duration::from_secs(20 * 60);
/// After a failure, such as being offline.
const RETRY: Duration = Duration::from_secs(60);

pub fn report(place: &Place) -> Option<Report> {
    KNOWN.lock().ok()?.as_ref().filter(|k| k.place == *place)?.report.clone()
}

/// Asks again if what is known is old. Posts `message` with `value` when it
/// arrives.
pub fn refresh(place: &Place, target: HWND, message: u32, value: usize) {
    let recent = KNOWN.lock().is_ok_and(|k| {
        k.as_ref().is_some_and(|k| {
            k.place == *place && k.at.elapsed() < if k.report.is_some() { FRESH } else { RETRY }
        })
    });
    if recent || ASKING.swap(true, Relaxed) {
        return;
    }
    let (place, target) = (place.clone(), target.0 as isize);
    std::thread::spawn(move || {
        let report = ask(&place);
        if let Ok(mut k) = KNOWN.lock() {
            // Yesterday's temperature would be wrong; a while ago's is fine.
            let old = k.take().filter(|k| k.place == place && k.at.elapsed() < FRESH * 6).and_then(|k| k.report);
            *k = Some(Known { place, at: Instant::now(), report: report.or(old) });
        }
        ASKING.store(false, Relaxed);
        let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(value), LPARAM(0)) };
    });
}

#[derive(Deserialize)]
struct Forecast {
    current: Current,
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: f32,
    weather_code: u32,
    is_day: u32,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    weather_code: Vec<u32>,
    sunrise: Vec<String>,
    sunset: Vec<String>,
    temperature_2m_max: Vec<f32>,
    temperature_2m_min: Vec<f32>,
}

fn ask(p: &Place) -> Option<Report> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset\
         &forecast_days=7&timezone=auto",
        p.latitude, p.longitude
    );
    read(&http::get(&url, 1 << 20, |_| {}).ok()?)
}

fn read(json: &[u8]) -> Option<Report> {
    let f: Forecast = serde_json::from_slice(json).ok()?;
    Some(Report {
        now: f.current.temperature_2m,
        code: f.current.weather_code,
        day: f.current.is_day == 1,
        sunrise: hour(&f.daily.sunrise),
        sunset: hour(&f.daily.sunset),
        days: (0..f.daily.time.len())
            .map_while(|i| {
                Some(Day {
                    name: clock::weekday(&f.daily.time[i]),
                    code: *f.daily.weather_code.get(i)?,
                    high: *f.daily.temperature_2m_max.get(i)?,
                    low: *f.daily.temperature_2m_min.get(i)?,
                })
            })
            .collect(),
    })
}

/// Of the first one, written as "2026-12-31T08:38".
fn hour(all: &[String]) -> String {
    all.first().and_then(|t| t.split_once('T')).map(|t| t.1.to_string()).unwrap_or_default()
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    results: Vec<City>,
}

#[derive(Deserialize)]
struct City {
    name: String,
    latitude: f32,
    longitude: f32,
    #[serde(default)]
    country: String,
}

/// Looks a city up by name. `Ok(None)` if there is none; an error, without a
/// connection.
pub fn find(name: &str, spanish: bool) -> Result<Option<Place>, http::Error> {
    let name: String = name.trim().bytes().take(120).map(escape).collect();
    if name.is_empty() {
        return Ok(None);
    }
    let language = if spanish { "es" } else { "en" };
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={name}&count=1&language={language}&format=json");
    Ok(city(&http::get(&url, 1 << 20, |_| {})?))
}

fn city(json: &[u8]) -> Option<Place> {
    let c = serde_json::from_slice::<Found>(json).ok()?.results.into_iter().next()?;
    let name = if c.country.is_empty() { c.name } else { format!("{}, {}", c.name, c.country) };
    Some(Place { name, latitude: c.latitude, longitude: c.longitude })
}

fn escape(b: u8) -> String {
    if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let json = br#"{"current":{"temperature_2m":6.4,"weather_code":3,"is_day":0},
            "daily":{"time":["2026-12-31","2027-01-01"],"weather_code":[3,61],"temperature_2m_max":[10.2,8],
            "temperature_2m_min":[-2.6,1.5],"sunrise":["2026-12-31T08:38","x"],"sunset":["2026-12-31T17:58","x"]}}"#;
        let r = read(json).unwrap();
        assert_eq!((r.now, r.code, r.day, r.sunrise.as_str(), r.sunset.as_str()), (6.4, 3, false, "08:38", "17:58"));
        assert_eq!((r.days.len(), r.days[1].code, r.days[1].high, r.days[0].low), (2, 61, 8.0, -2.6));
        assert_eq!(read(b"<html>"), None);
        let json = br#"{"results":[{"name":"Madrid","latitude":40.4,"longitude":-3.7,"country":"Spain"}]}"#;
        assert_eq!(city(json).unwrap().name, "Madrid, Spain");
        assert_eq!(city(br#"{"generationtime_ms":0.1}"#), None);
        assert_eq!("a ñ&".bytes().map(escape).collect::<String>(), "a%20%C3%B1%26");
    }

    /// Needs a connection: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn real_weather() {
        let place = find("Madrid", true).unwrap().unwrap();
        assert_eq!(place.name, "Madrid, España");
        let r = ask(&place).unwrap();
        assert!((-40.0..60.0).contains(&r.now) && r.days.len() == 7 && r.sunrise < r.sunset, "{r:?}");
        assert_eq!(find("zzzzqqqxx", true), Ok(None));
    }
}
