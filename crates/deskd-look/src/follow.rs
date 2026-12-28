//! Applies what someone changes in look.toml by hand, and passes the look on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use deskd_core::config::write_atomic;
use deskd_core::hypr::Hypr;
use deskd_core::look::Look;
use deskd_core::paths::Paths;
use deskd_ui::Host;
use deskd_ui::glib;
use deskd_ui::jobs::{Newest, background};
use deskd_ui::menu::Context;

use crate::wallpaper::{Target, restore};
use crate::{font, theme};

/// How the copy for the Python popups starts. It isn't the user's choice, so it isn't
/// imported.
pub const WRITTEN_BY_DESKD: &str = "# Written by deskd";

/// Open apps redraw with each new font size, so wait for the last one.
const QUIET: Duration = Duration::from_millis(400);

type Wanted = (Paths, Option<Hypr>, Look);

/// Keep the desktop like look.toml from now on.
pub fn follow(host: &Rc<Host>, context: &Context) {
    let (style, notify) = (context.clone(), context.clone());
    let switcher = Newest::new(
        |(paths, hypr, look): Wanted| {
            let result = apply(&paths, hypr.as_ref(), &look);
            result.map_err(|error| format!("{error:#}"))
        },
        move |result| {
            style.refresh_style();
            if let Err(problem) = result {
                notify.notify("look.toml", &problem);
            }
        },
    );
    let size = Cell::new(0);
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let context = context.clone();
    host.follow_look(move |look| {
        write_old(&context.paths, look);
        if differs(&context.paths, look) {
            switcher.start((context.paths.clone(), context.hypr.clone(), look.clone()));
        }
        let new = look.text.size.get();
        if size.replace(new) == new {
            return;
        }
        if let Some(timer) = timer.take() {
            timer.remove();
        }
        let (context, done) = (context.clone(), timer.clone());
        timer.replace(Some(glib::timeout_add_local_once(QUIET, move || {
            done.take(); // it has run, so it can't be removed any more
            background(
                move || font::apply(new).map_err(|error| format!("{error:#}")),
                move |result| {
                    if let Err(problem) = result {
                        context.notify("Couldn't change the font size of apps", &problem);
                    }
                },
            );
        })));
    });
}

fn differs(paths: &Paths, look: &Look) -> bool {
    let current = theme::current(paths);
    let wanted = look.theme.clone().or(current.clone());
    let image_differs = |target: Target| {
        let image = target.wanted(paths, look, wanted.as_deref().unwrap_or_default());
        image.is_some() && image != target.current(paths)
    };
    wanted != current || Target::ALL.into_iter().any(image_differs)
}

fn apply(paths: &Paths, hypr: Option<&Hypr>, look: &Look) -> anyhow::Result<()> {
    let current = theme::current(paths);
    match &look.theme {
        Some(name) if current.as_ref() != Some(name) => theme::switch(paths, hypr, name),
        _ => restore(paths, hypr, &current.unwrap_or_default(), look),
    }
}

/// The Python popups that are left read the look from this file.
fn write_old(paths: &Paths, look: &Look) {
    let file = paths.user_config.join("waybar/appearance.conf");
    let popups = paths
        .user_config
        .join("waybar/scripts/hyprbar/appearance.py");
    if !popups.exists() {
        return;
    }
    let text = format!(
        "{WRITTEN_BY_DESKD} for the Python popups.\ntext_size\t{}\nrow_spacing\t{}\n\
         corners\t{}\nopacity\t{}\nanimation\t{}\n",
        look.text.size.get(),
        look.menus.row_spacing.get(),
        look.menus.corners.get(),
        look.menus.opacity.get(),
        look.slide_ms(),
    );
    if std::fs::read_to_string(&file).ok().as_ref() != Some(&text)
        && let Err(error) = write_atomic(&file, &text)
    {
        eprintln!("{}: {error}", file.display());
    }
}
