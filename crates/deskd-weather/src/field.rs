//! The weather in the bar and on the lock screen.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use anyhow::{Result, bail};
use deskd_core::field::{Field, Marker, Printer};
use deskd_core::paths::Paths;
use deskd_core::settings::Settings;
use deskd_core::{command, config};

/// How old the weather may get.
const FRESH: Duration = Duration::from_secs(30 * 60);
/// How often the field looks whether it got older than that.
const CHECK: Duration = Duration::from_secs(5 * 60);
/// More than "☀️ +100°F" takes. Longer answers are error messages.
const LONGEST: usize = 30;

/// Show the weather, active while the forecast is open.
pub fn run_field(paths: &Paths) -> Result<()> {
    let forecast = Marker::new(paths, "weather");
    let mut printer = Printer::default();
    let mut checked: Option<Instant> = None;
    let mut download: Option<thread::JoinHandle<()>> = None;
    loop {
        if checked.is_none_or(|checked| checked.elapsed() >= CHECK) {
            checked = Some(Instant::now());
            let paths = paths.clone();
            download = Some(thread::spawn(move || {
                if let Err(error) = refresh(&paths) {
                    eprintln!("no new weather: {error:#}");
                }
            }));
        }
        let text = cached(paths);
        let mut class: Vec<_> = temperature_class(&text).into_iter().collect();
        if forecast.is_there() {
            class.push("active");
        }
        printer.print(&Field {
            text,
            tooltip: None,
            class,
        })?;
        let downloading = download
            .as_ref()
            .is_some_and(|download| !download.is_finished());
        let pause = Duration::from_secs(if downloading { 1 } else { 60 });
        forecast.wait(SystemTime::now() + pause)?;
    }
}

/// The weather as one line, new if possible.
pub fn line(paths: &Paths) -> String {
    if let Err(error) = refresh(paths) {
        eprintln!("no new weather: {error:#}");
    }
    cached(paths)
}

fn cache(paths: &Paths) -> PathBuf {
    paths.cache.join("hypr-weather")
}

fn cached(paths: &Paths) -> String {
    let text = fs::read_to_string(cache(paths)).unwrap_or_default();
    text.lines().next().unwrap_or_default().to_owned()
}

/// Whether a download isn't old, and the settings aren't newer.
pub(crate) fn is_fresh(paths: &Paths, download: &Path) -> bool {
    let changed = |file: &Path| fs::metadata(file).and_then(|data| data.modified()).ok();
    changed(download).is_some_and(|downloaded| {
        downloaded.elapsed().is_ok_and(|age| age < FRESH)
            && changed(&Settings::file(paths)).is_none_or(|edited| edited <= downloaded)
    })
}

/// Download the weather if it is old.
fn refresh(paths: &Paths) -> Result<()> {
    let settings = Settings::load(paths)?;
    if is_fresh(paths, &cache(paths)) {
        return Ok(());
    }
    // The icon and the temperature in °F.
    let address = url(&settings.weather.location, "format=%c%t&u");
    let answer = command::output(&["curl", "-fsS", "--max-time", "4", &address])?;
    let text = tidy(&answer);
    if !text.contains('°') || text.chars().count() > LONGEST {
        bail!("wttr.in sent something else");
    }
    config::write_atomic(&cache(paths), &format!("{text}\n"))?;
    Ok(())
}

pub(crate) fn url(location: &str, wanted: &str) -> String {
    let mut url = "https://wttr.in/".to_owned();
    for byte in location.trim().bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~,+".contains(&byte) {
            url.push(byte.into());
        } else {
            url += &format!("%{byte:02X}");
        }
    }
    url + "?" + wanted
}

/// Without extra spaces, and without what means something in Pango markup.
fn tidy(text: &str) -> String {
    let text = text.replace(['<', '>', '&', '"', '\\'], "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn temperature_class(text: &str) -> Option<&'static str> {
    let before = text.split_once('°')?.0;
    let digits = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (sign, degrees) = before.split_at(digits);
    let degrees: i32 = degrees.parse().ok()?;
    Some(
        match if sign.ends_with('-') {
            -degrees
        } else {
            degrees
        } {
            ..0 => "temp-frigid",
            0..=32 => "temp-icy",
            33..=40 => "temp-cold",
            41..=54 => "temp-cool",
            55..=75 => "temp-mild",
            76..=89 => "temp-warm",
            90.. => "temp-hot",
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperatures_pick_a_class() {
        for (text, class) in [
            ("❄️ -5°F", "temp-frigid"),
            ("❄️ -0°F", "temp-icy"),
            ("❄️ +32°F", "temp-icy"),
            ("☁️ +33°F", "temp-cold"),
            ("☁️ 54°F", "temp-cool"),
            ("☀️ +75°F", "temp-mild"),
            ("☀️ +89°F", "temp-warm"),
            ("☀️ +90°F", "temp-hot"),
        ] {
            assert_eq!(temperature_class(text), Some(class), "{text}");
        }
        assert_eq!(temperature_class(""), None);
        assert_eq!(temperature_class("☀️ °F"), None);
    }

    #[test]
    fn places_fit_in_an_address() {
        assert_eq!(url("", "format=j1"), "https://wttr.in/?format=j1");
        assert_eq!(
            url("Köln/?x", "format=j1"),
            "https://wttr.in/K%C3%B6ln%2F%3Fx?format=j1"
        );
    }
}
