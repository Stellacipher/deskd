//! Displays: resolution, scale, rotation and arrangement.
//!
//! `display.toml` holds what was chosen. deskd writes a copy that `monitors.lua` applies
//! whenever Hyprland loads its config, so Hyprland doesn't need deskd.

mod menu;
mod monitor;
mod rule;
mod store;
mod trial;

pub use menu::DisplayMenu;
pub use store::import;
pub use trial::run as run_trial;
