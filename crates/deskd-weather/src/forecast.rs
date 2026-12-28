//! The weather now and on the next days.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use deskd_core::paths::Paths;
use deskd_core::settings::Settings;
use deskd_core::text::clean;
use deskd_core::{command, config};
use jiff::civil::Date;
use serde_json::Value;

use crate::field::{is_fresh, url};

#[derive(Debug, PartialEq)]
pub struct Forecast {
    pub place: String,
    /// Such as "Partly cloudy".
    pub sky: String,
    /// With its icon.
    pub temperature: String,
    /// (name, value)
    pub details: [(&'static str, String); 4],
    pub days: Vec<Day>,
}

#[derive(Debug, PartialEq)]
pub struct Day {
    pub date: Option<Date>,
    pub icon: &'static str,
    /// The highest and the lowest.
    pub temperatures: String,
}

fn cache(paths: &Paths) -> PathBuf {
    paths.cache.join("deskd-forecast.json")
}

/// The last download, of any age.
pub fn cached(paths: &Paths) -> Option<Forecast> {
    parse(&fs::read_to_string(cache(paths)).ok()?).ok()
}

pub fn is_new(paths: &Paths) -> bool {
    is_fresh(paths, &cache(paths))
}

/// Takes a few seconds at most.
pub fn download(paths: &Paths) -> Result<Forecast> {
    let settings = Settings::load(paths)?;
    let address = url(&settings.weather.location, "format=j1");
    let answer = command::output(&["curl", "-fsS", "--max-time", "6", &address])?;
    let forecast = parse(&answer)?;
    config::write_atomic(&cache(paths), &answer)?;
    Ok(forecast)
}

fn parse(text: &str) -> Result<Forecast> {
    let data: Value = serde_json::from_str(text).context("wttr.in sent something else")?;
    read(&data).context("wttr.in left something out")
}

fn read(data: &Value) -> Option<Forecast> {
    let now = &data["current_condition"][0];
    let text = |value: &Value| value.as_str().map(clean).filter(|text| !text.is_empty());
    let days = data["weather"].as_array()?.iter().take(3).map(|day| {
        // Every three hours, so this is around noon.
        let hours = day["hourly"].as_array().map_or(&[][..], Vec::as_slice);
        let noon = hours
            .get(hours.len() / 2)
            .and_then(|hour| hour["weatherCode"].as_str());
        Some(Day {
            date: day["date"].as_str().and_then(|date| date.parse().ok()),
            icon: icon(noon.unwrap_or_default()),
            temperatures: format!(
                "{}°F / {}°F",
                text(&day["maxtempF"])?,
                text(&day["mintempF"])?
            ),
        })
    });
    let days = days
        .collect::<Option<Vec<_>>>()
        .filter(|days| !days.is_empty())?;
    let sky = icon(now["weatherCode"].as_str()?);
    Some(Forecast {
        place: text(&data["nearest_area"][0]["areaName"][0]["value"])?,
        sky: text(&now["weatherDesc"][0]["value"])?,
        temperature: format!("{sky} {}°F", text(&now["temp_F"])?)
            .trim()
            .to_owned(),
        details: [
            ("Feels", format!("{}°F", text(&now["FeelsLikeF"])?)),
            ("Humidity", format!("{}%", text(&now["humidity"])?)),
            ("Wind", format!("{} mph", text(&now["windspeedMiles"])?)),
            ("UV", text(&now["uvIndex"]).unwrap_or_else(|| "-".into())),
        ],
        days,
    })
}

/// The icon for one of the codes of World Weather Online.
fn icon(code: &str) -> &'static str {
    match code {
        "113" => "☀️",
        "116" => "⛅️",
        "119" | "122" => "☁️",
        "143" | "248" | "260" => "🌫",
        "176" | "263" | "266" | "293" | "296" | "353" => "🌦",
        "179" | "182" | "185" | "281" | "284" | "299" | "302" | "305" | "308" | "311" | "314"
        | "317" | "350" | "356" | "359" | "374" | "377" => "🌧",
        "200" | "386" | "389" | "392" => "⛈",
        "227" | "320" | "323" | "326" | "362" | "365" | "368" => "🌨",
        "230" | "329" | "332" | "335" | "338" | "371" | "395" => "❄️",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample() -> Value {
        let day = |date: &str| {
            json!({"date": date, "maxtempF": "50", "mintempF": "-4",
                "hourly": [{"weatherCode": "113"}, {"weatherCode": "230"}, {"weatherCode": "1"}]})
        };
        json!({
            "current_condition": [{"weatherCode": "116", "temp_F": "41", "FeelsLikeF": "37",
                "humidity": "80", "windspeedMiles": "9",
                "weatherDesc": [{"value": "Partly cloudy "}]}],
            "nearest_area": [{"areaName": [{"value": "Midland"}]}],
            "weather": [day("2026-12-28"), day("2026-12-29"), day("odd"), day("2026-12-31")],
        })
    }

    #[test]
    fn reads_what_is_shown() {
        let forecast = read(&sample()).unwrap();
        assert_eq!(
            (forecast.temperature.as_str(), forecast.sky.as_str()),
            ("⛅️ 41°F", "Partly cloudy")
        );
        assert_eq!(forecast.details[3], ("UV", "-".to_owned()));
        assert_eq!(forecast.days.len(), 3);
        assert_eq!(forecast.days[0].icon, "❄️");
        assert_eq!(forecast.days[0].temperatures, "50°F / -4°F");
        assert_eq!(forecast.days[2].date, None);
    }

    #[test]
    fn a_missing_part_is_a_mistake() {
        for part in ["current_condition", "nearest_area", "weather"] {
            for value in [Value::Null, json!([])] {
                let mut data = sample();
                data[part] = value;
                assert_eq!(read(&data), None, "{part}");
            }
        }
        assert!(parse("Unknown location").is_err());
    }
}
