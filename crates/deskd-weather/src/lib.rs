//! The weather from wttr.in: in the bar, on the lock screen, and as a forecast.

mod field;
mod forecast;
mod menu;

pub use field::{line, run_field};
pub use menu::WeatherMenu;
