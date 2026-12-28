//! The one list of menus. To add one, write its crate and name it here.

use std::path::Path;
use std::rc::Rc;

use deskd_audio::SoundMenu;
use deskd_bluetooth::BluetoothMenu;
use deskd_calendar::CalendarMenu;
use deskd_clamav::ClamavMenu;
use deskd_control::{ControlMenu, SettingsMenu};
use deskd_core::config::{self, ConfigError};
use deskd_core::paths::Paths;
use deskd_core::settings::Settings;
use deskd_disk::DiskMenu;
use deskd_display::DisplayMenu;
use deskd_keybinds::KeybindsMenu;
use deskd_look::{AppearanceMenu, ThemeMenu, WallpaperMenu};
use deskd_pointer::PointerMenu;
use deskd_power::{PowerMenu, UsageMenu};
use deskd_system::{CpuMenu, MemoryMenu};
use deskd_ui::Host;
use deskd_ui::look::Look;
use deskd_ui::menu::{Context, Menu};
use deskd_updates::UpdatesMenu;
use deskd_weather::WeatherMenu;
use deskd_wifi::WifiMenu;

fn menus() -> Vec<Registered> {
    vec![
        registered::<ControlMenu>(),
        registered::<SettingsMenu>(),
        registered::<AppearanceMenu>(),
        registered::<ThemeMenu>(),
        registered::<WallpaperMenu>(),
        registered::<PointerMenu>(),
        registered::<CalendarMenu>(),
        registered::<WeatherMenu>(),
        registered::<DisplayMenu>(),
        registered::<KeybindsMenu>(),
        registered::<MemoryMenu>(),
        registered::<CpuMenu>(),
        registered::<SoundMenu>(),
        registered::<PowerMenu>(),
        registered::<UsageMenu>(),
        registered::<UpdatesMenu>(),
        registered::<WifiMenu>(),
        registered::<DiskMenu>(),
        registered::<ClamavMenu>(),
        registered::<BluetoothMenu>(),
    ]
}

struct Registered {
    name: &'static str,
    add: fn(&Rc<Host>),
    /// Reads its settings file.
    check: fn(&Path) -> Result<(), ConfigError>,
}

fn registered<M: Menu>() -> Registered {
    Registered {
        name: M::NAME,
        add: |host| host.add::<M>(),
        check: |file| config::load::<M::Config>(file).map(|_| ()),
    }
}

pub fn register(host: &Rc<Host>, context: &Context) {
    let (paths, hypr) = (context.paths.clone(), context.hypr.clone());
    host.add_check(move || match Settings::load(&paths) {
        Ok(settings) => {
            deskd_bar::set_reveal(hypr.as_ref(), settings.bar.over_fullscreen);
            None
        }
        Err(mistake) => Some(mistake),
    });
    let paths = context.paths.clone();
    host.add_check(move || deskd_look::theme::themes(&paths).err());
    menus().iter().for_each(|menu| (menu.add)(host));
    deskd_look::follow(host, context);
}

/// The mistakes in the settings files.
pub fn check(paths: &Paths) -> Vec<ConfigError> {
    let settings = Settings::load(paths).err();
    let look = Look::load(paths).err();
    let themes = deskd_look::theme::themes(paths).err();
    settings
        .into_iter()
        .chain(look)
        .chain(themes)
        .chain(menus().iter().filter_map(|menu| {
            let file = paths.config.join(format!("{}.toml", menu.name));
            (menu.check)(&file).err()
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_link_leads_to_a_menu() {
        let names: Vec<&str> = menus().iter().map(|menu| menu.name).collect();
        for name in deskd_control::linked() {
            assert!(names.contains(&name), "{name}");
        }
    }
}
