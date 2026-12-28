//! Sound: the volume and mute keys, and the menu.

mod keys;
mod menu;
mod sound;

pub use keys::{change_volume, toggle_microphone, toggle_mute};
pub use menu::SoundMenu;
