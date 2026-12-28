//! ClamAV: scans for viruses, which run in a terminal.

mod menu;
mod scan;

pub use menu::ClamavMenu;
pub use scan::{Target, scan, update};
