//! Updates for the system and Flatpak: install and hold packages, and tell what automatic
//! updates did.
//!
//! A held package is skipped by manual and automatic updates until it is released. The
//! package managers have their own ways to hold, and Flatpak holds are masks. What needs
//! root goes through system/deskd-updates, which `install-updates.sh` puts in /usr/local/libexec.

mod install;
mod manager;
mod menu;
mod packages;
mod past;
mod programs;
mod report;

pub use install::{install, set_automatic};
pub use menu::UpdatesMenu;
pub use report::{report_automatic, show_and_wait};
