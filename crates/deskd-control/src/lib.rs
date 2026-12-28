//! The control panel and Settings: the menus that lead to all others. Typing filters
//! them.

use std::cell::OnceCell;
use std::rc::Rc;

use deskd_core::config::{self, Change};
use deskd_core::settings::Settings;
use deskd_ui::edge::Along;
use deskd_ui::list::Picker;
use deskd_ui::menu::{Card, Context, HOME, Menu, NoSettings};
use deskd_ui::rows::Row;

/// Where a link leads.
#[derive(Clone, Copy)]
enum To {
    Menu(&'static str),
    /// A program with its arguments.
    Program(&'static [&'static str]),
    /// A script in ~/.config.
    Script(&'static str),
    Notifications,
}

struct Link {
    to: To,
    icon: &'static str,
    text: &'static str,
    /// What else finds it.
    words: &'static str,
}

const fn link(to: To, icon: &'static str, text: &'static str, words: &'static str) -> Link {
    Link {
        to,
        icon,
        text,
        words,
    }
}

const APPS: &[&str] = &[
    "rofi",
    "-show",
    "combi",
    "-combi-modes",
    "drun#run",
    "-modes",
    "combi",
];

const CONTROL: [Link; 6] = [
    link(To::Program(APPS), "\u{f0c9}", "Apps", "launcher programs"),
    link(
        To::Script("rofi/menus/clamav.sh"),
        "\u{f132}",
        "ClamAV",
        "virus antivirus scan",
    ),
    link(
        To::Script("rofi/menus/disk.sh"),
        "\u{f02ca}",
        "Disk",
        "storage space",
    ),
    link(To::Notifications, "\u{f0f3}", "Notifications", ""),
    link(
        To::Menu("power"),
        "\u{23fb}",
        "Power",
        "battery shut down restart suspend lock log out",
    ),
    link(To::Menu("settings"), "\u{f013}", "Settings", ""),
];

const SETTINGS: [Link; 10] = [
    link(
        To::Menu("appearance"),
        "\u{f1fc}",
        "Appearance",
        "font text size corners opacity animation ui",
    ),
    link(To::Menu("bluetooth"), "\u{f293}", "Bluetooth", ""),
    link(
        To::Menu("display"),
        "\u{f108}",
        "Displays",
        "monitor screen resolution scale",
    ),
    link(
        To::Menu("keybinds"),
        "\u{f11c}",
        "Keybinds",
        "keyboard shortcuts",
    ),
    link(
        To::Menu("pointer"),
        "\u{f245}",
        "Mouse & trackpad",
        "touchpad pointer",
    ),
    link(
        To::Menu("audio"),
        "\u{f028}",
        "Sound",
        "audio volume output microphone",
    ),
    link(To::Menu("theme"), "\u{f042}", "Theme", "colors dark light"),
    link(To::Menu("updates"), "\u{f021}", "Updates", ""),
    link(
        To::Menu("wallpaper"),
        "\u{f03e}",
        "Wallpaper",
        "background image",
    ),
    link(
        To::Menu("wifi"),
        "\u{f1eb}",
        "Wi-Fi",
        "wifi network internet",
    ),
];

fn follow(context: &Context, to: To) {
    match to {
        To::Menu(name) => context.go_to(name),
        To::Program(words) => context.leave_for(words),
        To::Script(path) => {
            let script = context.paths.user_config.join(path);
            context.leave_for(&[&script.to_string_lossy()]);
        }
        To::Notifications => {
            context.close();
            if let Err(error) = deskd_media::toggle_panel() {
                context.notify("Notifications", &format!("{error:#}"));
            }
        }
    }
}

fn add_links(context: &Context, picker: &Picker, links: &'static [Link]) {
    for link in links {
        let (context, to) = (context.clone(), link.to);
        let key = match to {
            To::Menu(name) => name, // Back selects the row by it
            _ => link.text,
        };
        let run = move || follow(&context, to);
        let row = Row::mark(key, link.text, link.icon, link.words, None, run);
        picker.list.add(&row);
    }
}

pub struct ControlMenu {
    context: Context,
    picker: OnceCell<Picker>,
}

impl Menu for ControlMenu {
    const NAME: &'static str = HOME;
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new(Self {
            context: context.clone(),
            picker: OnceCell::new(),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let picker = Picker::new(card, false);
        add_links(&self.context, &picker, &CONTROL);
        let _ = self.picker.set(picker);
    }

    fn rows(&self) -> Vec<Row> {
        self.picker.get().map(Picker::rows).unwrap_or_default()
    }

    fn searched(&self, text: &str) {
        if let Some(picker) = self.picker.get() {
            picker.searched(text);
        }
    }
}

pub struct SettingsMenu {
    context: Context,
    picker: OnceCell<Picker>,
    bar: OnceCell<Row>,
}

impl Menu for SettingsMenu {
    const NAME: &'static str = "settings";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new(Self {
            context: context.clone(),
            picker: OnceCell::new(),
            bar: OnceCell::new(),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let picker = Picker::new(card, true);
        let menu = Rc::downgrade(self);
        let bar =
            Row::toggle_with_mark("bar", "Bar over fullscreen", Some("\u{f2d0}"), move |on| {
                if let Some(menu) = menu.upgrade() {
                    menu.set_bar(on);
                }
            });
        picker.list.add(&bar);
        add_links(&self.context, &picker, &SETTINGS);
        let _ = (self.picker.set(picker), self.bar.set(bar));
    }

    fn rows(&self) -> Vec<Row> {
        self.picker.get().map(Picker::rows).unwrap_or_default()
    }

    fn searched(&self, text: &str) {
        if let Some(picker) = self.picker.get() {
            picker.searched(text);
        }
    }

    fn opened(&self) {
        self.show_bar();
    }
}

impl SettingsMenu {
    fn show_bar(&self) {
        if let (Some(bar), Ok(settings)) = (self.bar.get(), Settings::load(&self.context.paths)) {
            bar.set_on(settings.bar.over_fullscreen);
        }
    }

    fn set_bar(&self, on: bool) {
        let change = ("bar", "over_fullscreen", Change::Set(on.into()));
        let saved = config::edit(&Settings::file(&self.context.paths), &[change]);
        if let (Err(problem), Some(picker)) = (saved, self.picker.get()) {
            picker.status.set(&format!("Not saved: {problem}"));
        }
        self.context.reload();
        self.show_bar();
    }
}
