//! The one list of menus. To add one, write its crate and name it here.

use std::fs;
use std::rc::Rc;

use anyhow::Result;
use deskd_audio::SoundMenu;
use deskd_bluetooth::BluetoothMenu;
use deskd_calendar::CalendarMenu;
use deskd_control::{ControlMenu, SettingsMenu};
use deskd_core::config::{self, Change, ConfigError};
use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_core::settings::Settings;
use deskd_display::DisplayMenu;
use deskd_keybinds::KeybindsMenu;
use deskd_look::{AppearanceMenu, ThemeMenu, WallpaperMenu};
use deskd_pointer::PointerMenu;
use deskd_pointer::settings::Store;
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
        registered::<BluetoothMenu>(),
    ]
}

struct Registered {
    add: fn(&Rc<Host>),
    check: fn(&Paths) -> Result<(), ConfigError>,
}

fn registered<M: Menu>() -> Registered {
    Registered {
        add: |host| host.add::<M>(),
        check: |paths| {
            config::load::<M::Config>(&paths.config.join(format!("{}.toml", M::NAME))).map(|_| ())
        },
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

/// Take over old settings that aren't in the TOML files yet. Returns what it took.
pub fn import(paths: &Paths) -> Result<Vec<&'static str>> {
    let mut imported = deskd_look::old::import(paths)?;
    if Store::new(paths.clone(), Hypr::from_env()).import()? {
        imported.push("Mouse & trackpad");
    }
    if deskd_display::import(paths)? {
        imported.push("Displays");
    }
    if deskd_keybinds::import(paths)? {
        imported.push("Keybinds");
    }
    let bar_off = paths.state.with_file_name("fullscreen-bar-off");
    if bar_off.exists() {
        let change = ("bar", "over_fullscreen", Change::Set(false.into()));
        config::edit(&Settings::file(paths), &[change])?;
        fs::remove_file(&bar_off)?;
        imported.push("Bar over fullscreen");
    }
    Ok(imported)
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
        .chain(menus().iter().filter_map(|menu| (menu.check)(paths).err()))
        .collect()
}
