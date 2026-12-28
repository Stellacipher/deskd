//! Updates for dnf and Flatpak: install and hold packages, and tell what automatic
//! updates did.
//!
//! A held package is skipped by manual and automatic updates until it is released. dnf
//! holds are versionlock entries, and Flatpak holds are masks. What needs root goes
//! through system/update-holds, which `install.sh --system` puts in /usr/local/libexec.

mod install;
mod menu;
mod packages;
mod past;
mod programs;
mod report;

pub use install::{install, set_automatic};
pub use menu::UpdatesMenu;
pub use report::{report_automatic, show_and_wait};
