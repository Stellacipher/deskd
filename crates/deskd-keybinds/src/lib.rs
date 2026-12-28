//! Hyprland's keybinds: find, change, add and turn off.
//!
//! `keybinds.toml` holds what was changed. deskd writes a copy that `keybinds.lua` applies
//! whenever Hyprland loads its config, so Hyprland doesn't need deskd.

mod binds;
mod editor;
mod menu;
mod store;

pub use menu::KeybindsMenu;
pub use store::import;
