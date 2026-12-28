//! The one list of menus. To add one, write its crate and name it here.

use std::rc::Rc;

use deskd_core::config::{self, ConfigError};
use deskd_core::paths::Paths;
use deskd_core::settings::Settings;
use deskd_pointer::PointerMenu;
use deskd_ui::Host;
use deskd_ui::look::Look;
use deskd_ui::menu::Menu;

fn menus() -> Vec<Registered> {
    vec![registered::<PointerMenu>()]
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

pub fn register(host: &Rc<Host>, paths: &Paths) {
    let paths = paths.clone();
    host.add_check(move || Settings::load(&paths).err());
    menus().iter().for_each(|menu| (menu.add)(host));
}

/// The mistakes in the settings files.
pub fn check(paths: &Paths) -> Vec<ConfigError> {
    let settings = Settings::load(paths).err();
    let look = config::load::<Look>(&paths.config.join("look.toml")).err();
    settings
        .into_iter()
        .chain(look)
        .chain(menus().iter().filter_map(|menu| (menu.check)(paths).err()))
        .collect()
}
