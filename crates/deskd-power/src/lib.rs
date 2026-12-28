//! The battery's warnings and log, the brightness keys, and the menus for power and battery
//! usage. The low-battery check is a process of its own without GTK, so that no problem with
//! the menus can stop the suspend.

mod battery;
mod brightness;
pub mod log;
mod menu;
mod state;
pub mod warn;

pub use brightness::change_brightness;
pub use menu::power::PowerMenu;
pub use menu::usage::UsageMenu;
