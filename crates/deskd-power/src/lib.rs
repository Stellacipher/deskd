//! The battery's warnings and log, and the brightness keys. No GTK, so that no problem
//! with the menus can stop the suspend.

mod battery;
mod brightness;
pub mod log;
pub mod warn;

pub use brightness::change_brightness;
