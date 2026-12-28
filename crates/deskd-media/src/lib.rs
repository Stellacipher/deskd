//! The player's buttons and title, and the notification bell, in the bar.

mod bell;
mod player;

pub use bell::{run_bell, toggle_panel};
pub use player::{Button, now_playing, raise, run_button, run_info};
