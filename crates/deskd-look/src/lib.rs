//! Themes, wallpapers and the look of the menus, and the menus to choose them.

pub mod files;
mod follow;
pub mod font;
mod hooks;
mod menus;
pub mod migrate;
pub mod theme;
pub mod wallpaper;

pub use follow::follow;
pub use menus::{AppearanceMenu, ThemeMenu, WallpaperMenu};
