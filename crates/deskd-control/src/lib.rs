//! The control panel and Settings: the menus that lead to all others. Typing filters
//! them.

use std::cell::OnceCell;
use std::rc::Rc;

use deskd_core::command::exists;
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
    /// The user's app launcher.
    Launcher,
    Notifications,
}

struct Link {
    to: To,
    icon: &'static str,
    text: &'static str,
    /// What else finds it.
    words: &'static str,
    /// Programs that it can use. It is only offered if one is installed.
    needs: &'static [&'static str],
}

const fn link(to: To, icon: &'static str, text: &'static str, words: &'static str) -> Link {
    Link {
        to,
        icon,
        text,
        words,
        needs: &[],
    }
}

impl Link {
    const fn needs(self, programs: &'static [&'static str]) -> Self {
        Self {
            needs: programs,
            ..self
        }
    }
}

const CONTROL: [Link; 6] = [
    link(To::Launcher, "\u{f0c9}", "Apps", "launcher programs"),
    link(
        To::Menu("clamav"),
        "\u{f132}",
        "ClamAV",
        "virus antivirus scan",
    )
    .needs(&["clamscan"]),
    link(To::Menu("disk"), "\u{f02ca}", "Disk", "storage space"),
    link(To::Notifications, "\u{f0f3}", "Notifications", "").needs(&["swaync-client"]),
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
    link(To::Menu("updates"), "\u{f021}", "Updates", "")
        .needs(&["dnf5", "apt-get", "pacman", "zypper", "flatpak"]),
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

/// The menus that these lead to.
pub fn linked() -> impl Iterator<Item = &'static str> {
    let links = CONTROL.iter().chain(&SETTINGS);
    links.filter_map(|link| match link.to {
        To::Menu(name) => Some(name),
        _ => None,
    })
}

/// Whether a link leads to something that works here.
fn offered(link: &Link, launcher: &str, exists: &dyn Fn(&str) -> bool) -> bool {
    match link.to {
        To::Launcher => exists(launcher),
        _ => link.needs.is_empty() || link.needs.iter().any(|program| exists(program)),
    }
}

fn follow(context: &Context, to: To) {
    match to {
        To::Menu(name) => context.go_to(name),
        To::Launcher => context.leave_for(context.apps().launcher.words()),
        To::Notifications => {
            context.close();
            if let Err(error) = deskd_media::toggle_panel() {
                context.notify("Notifications", &format!("{error:#}"));
            }
        }
    }
}

/// A menu of links.
struct Links {
    picker: Picker,
    /// What shows above the links.
    top: Vec<Row>,
    links: Vec<(&'static Link, Row)>,
}

impl Links {
    fn new(context: &Context, picker: Picker, top: Vec<Row>, links: &'static [Link]) -> Self {
        let links = links.iter().map(|link| {
            let (context, to) = (context.clone(), link.to);
            let key = match to {
                To::Menu(name) => name, // Back selects the row by it
                _ => link.text,
            };
            let run = move || follow(&context, to);
            let row = Row::mark(key, link.text, link.icon, link.words, None, run);
            (link, row)
        });
        let links = Self {
            picker,
            top,
            links: links.collect(),
        };
        links.look(context);
        links
    }

    /// Offer what works now, as programs can be installed at any time.
    fn look(&self, context: &Context) {
        let apps = context.apps();
        let launcher = &apps.launcher.words()[0];
        let links = self.links.iter();
        let links = links.filter(|(link, _)| offered(link, launcher, &exists));
        let rows = self.top.iter().chain(links.map(|(_, row)| row));
        self.picker.list.set_rows(rows.cloned().collect());
    }
}

pub struct ControlMenu {
    context: Context,
    links: OnceCell<Links>,
}

impl Menu for ControlMenu {
    const NAME: &'static str = HOME;
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new(Self {
            context: context.clone(),
            links: OnceCell::new(),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let picker = Picker::new(card, false);
        let links = Links::new(&self.context, picker, Vec::new(), &CONTROL);
        let _ = self.links.set(links);
    }

    fn rows(&self) -> Vec<Row> {
        let links = self.links.get();
        links.map(|links| links.picker.rows()).unwrap_or_default()
    }

    fn searched(&self, text: &str) {
        if let Some(links) = self.links.get() {
            links.picker.searched(text);
        }
    }

    fn opened(&self) {
        if let Some(links) = self.links.get() {
            links.look(&self.context);
        }
    }
}

pub struct SettingsMenu {
    context: Context,
    links: OnceCell<Links>,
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
            links: OnceCell::new(),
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
        let links = Links::new(&self.context, picker, vec![bar.clone()], &SETTINGS);
        let _ = (self.links.set(links), self.bar.set(bar));
    }

    fn rows(&self) -> Vec<Row> {
        let links = self.links.get();
        links.map(|links| links.picker.rows()).unwrap_or_default()
    }

    fn searched(&self, text: &str) {
        if let Some(links) = self.links.get() {
            links.picker.searched(text);
        }
    }

    fn opened(&self) {
        if let Some(links) = self.links.get() {
            links.look(&self.context);
        }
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
        if let (Err(problem), Some(links)) = (saved, self.links.get()) {
            links.picker.status.set(&format!("Not saved: {problem}"));
        }
        self.context.reload();
        self.show_bar();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The links that show if only these programs are here.
    fn offered_with(programs: &[&str]) -> Vec<&'static str> {
        let links = CONTROL.iter().chain(&SETTINGS);
        let exists = |program: &str| programs.contains(&program);
        let links = links.filter(|link| offered(link, "fuzzel", &exists));
        links.map(|link| link.text).collect()
    }

    #[test]
    fn links_need_their_programs() {
        let plain = offered_with(&[]);
        for name in ["Apps", "ClamAV", "Notifications", "Updates"] {
            assert!(!plain.contains(&name), "{name}");
        }
        assert!(plain.contains(&"Disk") && plain.contains(&"Wi-Fi"));
        for (program, name) in [
            ("fuzzel", "Apps"),
            ("clamscan", "ClamAV"),
            ("swaync-client", "Notifications"),
            ("dnf5", "Updates"),
            ("apt-get", "Updates"),
            ("pacman", "Updates"),
            ("zypper", "Updates"),
            ("flatpak", "Updates"),
        ] {
            let found = offered_with(&[program]);
            assert!(found.contains(&name), "{program}");
            assert_eq!(found.len(), plain.len() + 1);
        }
    }
}
