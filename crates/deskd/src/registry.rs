//! The one list of menus. To add one, write its crate and name it here.

use std::rc::Rc;

use deskd_core::config::{self, ConfigError};
use deskd_core::paths::Paths;
use deskd_pointer::PointerMenu;
use deskd_ui::Host;
use deskd_ui::look::Look;
use deskd_ui::menu::Menu;

fn menus() -> Vec<Registered> {
    vec![registered::<PointerMenu>()]
}

struct Registered {
    name: &'static str,
    add: fn(&Rc<Host>),
    check: fn(&Paths) -> Result<(), ConfigError>,
}

fn registered<M: Menu>() -> Registered {
    Registered {
        name: M::NAME,
        add: |host| host.add::<M>(),
        check: |paths| {
            config::load::<M::Config>(&paths.config.join(format!("{}.toml", M::NAME))).map(|_| ())
        },
    }
}

pub fn names() -> Vec<&'static str> {
    menus().iter().map(|menu| menu.name).collect()
}

pub fn register(host: &Rc<Host>) {
    menus().iter().for_each(|menu| (menu.add)(host));
}

/// The mistakes in the settings files.
pub fn check(paths: &Paths) -> Vec<ConfigError> {
    let look = config::load::<Look>(&paths.config.join("look.toml")).err();
    look.into_iter()
        .chain(menus().iter().filter_map(|menu| (menu.check)(paths).err()))
        .collect()
}
