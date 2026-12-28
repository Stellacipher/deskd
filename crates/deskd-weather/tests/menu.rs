use std::fs::File;
use std::time::{Duration, SystemTime};

use deskd_testing::Desk;
use deskd_ui::gdk::Key;
use deskd_weather::WeatherMenu;

const CACHE: &str = ".cache/deskd-forecast.json";

fn report(temperature: i32) -> String {
    format!(
        r#"{{"current_condition": [{{"weatherCode": "116", "temp_F": "{temperature}",
        "FeelsLikeF": "37", "humidity": "80", "windspeedMiles": "9", "uvIndex": "2",
        "weatherDesc": [{{"value": "Partly cloudy"}}]}}],
        "nearest_area": [{{"areaName": [{{"value": "A place with a rather long name"}}]}}],
        "weather": [{{"date": "2026-12-28", "maxtempF": "50", "mintempF": "40", "hourly": []}}]}}"#
    )
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn forecast() {
    let desk = Desk::new();
    desk.write(
        ".config/deskd/config.toml",
        "[weather]\nlocation = \"IKW\"\n",
    );
    desk.add::<WeatherMenu>();

    // Without a network, and nothing from before.
    desk.program("curl", "sleep 0.2; exit 6");
    desk.host.open("weather");
    assert!(desk.shows("Loading weather…"));
    desk.wait("the failure", || desk.shows("Weather unavailable"));
    assert_eq!(
        desk.log(),
        ["curl -fsS --max-time 6 https://wttr.in/IKW?format=j1"]
    );

    desk.write("answer", report(41));
    desk.program("curl", "sleep 0.2; cat \"$HOME/answer\"");
    desk.open("weather");
    desk.wait("the forecast", || desk.shows("⛅️ 41°F"));
    for text in ["Feels", "37°F", "9 mph", "50°F / 40°F"] {
        assert!(desk.shows(text), "{text}");
    }
    assert!(desk.path(".local/state/deskd/weather-open").exists());
    desk.tap(Key::Escape);
    assert!(!desk.path(".local/state/deskd/weather-open").exists());

    // Not old yet.
    desk.log();
    desk.open("weather");
    desk.idle(Duration::from_millis(50));
    assert!(desk.log().is_empty());

    // Old: it shows until there is a new one, also if that fails.
    let age = || {
        let cache = File::options().write(true).open(desk.path(CACHE)).unwrap();
        cache
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
    };
    age();
    desk.write("answer", report(-3));
    desk.open("weather");
    assert!(desk.shows("41°F"));
    desk.wait("the new one", || desk.shows("-3°F"));
    age();
    desk.write("answer", "Unknown location");
    desk.open("weather");
    desk.idle(Duration::from_millis(400));
    assert!(desk.shows("-3°F"));
    desk.write("answer", report(20));
    desk.check_sizes();
}
