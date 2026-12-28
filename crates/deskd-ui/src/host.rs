//! Holds every menu and shows one at a time.

use std::cell::RefCell;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Instant;
use std::{env, fs};

use deskd_core::config::{self, ConfigError};
use gtk4::gdk::{Key, ModifierType};
use gtk4::gio;
use gtk4::glib::{self, translate::IntoGlib};
use gtk4::prelude::*;

use crate::keys::Held;
use crate::look::Look;
use crate::menu::{Card, Context, Menu};
use crate::rows::{Row, Used};
use crate::style::Style;
use crate::window::MenuWindow;

/// The bar's height when Hyprland can't be asked.
const DEFAULT_BAR_HEIGHT: i32 = 29;

pub struct Host {
    context: Context,
    look: RefCell<Look>,
    style: Style,
    menus: RefCell<Vec<Rc<Entry>>>,
    current: RefCell<Option<Rc<Entry>>>,
    held: RefCell<Held>,
    events: RefCell<Option<glib::JoinHandle<()>>>,
    /// The mistakes in settings files that were reported and are still there.
    mistakes: RefCell<Vec<ConfigError>>,
    checks: RefCell<Vec<Check>>,
}

/// Finds the mistake in a settings file that no menu reads.
type Check = Box<dyn Fn() -> Option<ConfigError>>;

/// A menu with its window.
struct Entry {
    name: &'static str,
    menu: Box<dyn AnyMenu>,
    window: MenuWindow,
    card: Card,
    selected: RefCell<String>,
}

/// A menu of any type, with the settings it has now.
trait AnyMenu {
    fn rows(&self) -> Vec<Row>;
    fn opened(&self);
    fn closed(&self);
    fn reload(&self) -> Result<(), ConfigError>;
}

struct Loaded<M: Menu> {
    menu: Rc<M>,
    file: PathBuf,
    config: RefCell<Option<M::Config>>,
}

impl<M: Menu> AnyMenu for Loaded<M> {
    fn rows(&self) -> Vec<Row> {
        self.menu.rows()
    }

    fn opened(&self) {
        self.menu.opened();
    }

    fn closed(&self) {
        self.menu.closed();
    }

    fn reload(&self) -> Result<(), ConfigError> {
        let config: M::Config = config::load(&self.file)?;
        if self.config.borrow().as_ref() != Some(&config) {
            self.config.replace(Some(config.clone()));
            self.menu.config_changed(config);
        }
        Ok(())
    }
}

impl Host {
    pub fn new(context: Context) -> Rc<Self> {
        if let Some(settings) = gtk4::Settings::default() {
            // Automatic rendering drops the top stroke of capitals at some sizes.
            // Manual uses the desktop's own hinting settings instead.
            settings.set_gtk_font_rendering(gtk4::FontRendering::Manual);
        }
        // A mistake is reported by the first reload_all.
        let look: Look = config::load(&look_file(&context)).unwrap_or_default();
        let style = Style::new(context.paths.user_config.join("waybar/colors.css"));
        style.refresh(&look);
        Rc::new(Self {
            context,
            look: RefCell::new(look),
            style,
            menus: RefCell::default(),
            current: RefCell::default(),
            held: RefCell::default(),
            events: RefCell::default(),
            mistakes: RefCell::default(),
            checks: RefCell::default(),
        })
    }

    /// Build a menu, hidden.
    pub fn add<M: Menu>(self: &Rc<Self>) {
        let file = self.context.paths.config.join(format!("{}.toml", M::NAME));
        let config: Option<M::Config> = config::load(&file).ok();
        let menu = M::new(&self.context, config.clone().unwrap_or_default());
        let config = RefCell::new(config);

        let look = self.look.borrow();
        let window = MenuWindow::new(look.menus.edge, M::ALONG, M::WIDTH);
        let card = Card::new(window.content.clone(), Rc::downgrade(self));
        menu.build(&card);
        window.resize(&look);
        self.connect(&window);
        window.prepare();
        self.menus.borrow_mut().push(Rc::new(Entry {
            name: M::NAME,
            menu: Box::new(Loaded { menu, file, config }),
            window,
            card,
            selected: RefCell::default(),
        }));
    }

    fn connect(self: &Rc<Self>, menu: &MenuWindow) {
        let window = &menu.window;
        let keys = gtk4::EventControllerKey::new();
        // Before GTK uses the arrow keys to move the focus.
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let host = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            host.upgrade()
                .is_some_and(|host| host.key(key, state))
                .into()
        });
        let host = Rc::downgrade(self);
        keys.connect_key_released(move |_, key, _, _| {
            if let Some(host) = host.upgrade() {
                host.key_released(key);
            }
        });
        window.add_controller(keys);

        // Sees every press first and never claims one, so clicks still reach the card.
        let press = gtk4::GestureClick::new();
        press.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let host = Rc::downgrade(self);
        press.connect_pressed(move |_, _, x, y| {
            let Some(host) = host.upgrade() else { return };
            let outside = host
                .entry()
                .is_some_and(|open| !open.window.is_on_card(x, y));
            if outside {
                host.close();
            }
        });
        window.add_controller(press);
    }

    /// The names of all menus.
    pub fn names(&self) -> Vec<&'static str> {
        self.menus.borrow().iter().map(|menu| menu.name).collect()
    }

    /// The name of the open menu.
    pub fn current(&self) -> Option<&'static str> {
        self.entry().map(|open| open.name)
    }

    pub fn window(&self, name: &str) -> Option<gtk4::Window> {
        self.find(name).map(|menu| menu.window.window.clone())
    }

    fn entry(&self) -> Option<Rc<Entry>> {
        self.current.borrow().clone()
    }

    fn find(&self, name: &str) -> Option<Rc<Entry>> {
        self.menus
            .borrow()
            .iter()
            .find(|menu| menu.name == name)
            .cloned()
    }

    /// Use another look, also for the menu that is open.
    pub fn set_look(&self, look: Look) {
        self.style.refresh(&look);
        for menu in &*self.menus.borrow() {
            menu.window.resize(&look);
        }
        self.look.replace(look);
    }

    /// Also report the mistakes that this finds.
    pub fn add_check(&self, check: impl Fn() -> Option<ConfigError> + 'static) {
        self.checks.borrow_mut().push(Box::new(check));
    }

    /// The folder with deskd's settings.
    pub(crate) fn settings_folder(&self) -> &Path {
        &self.context.paths.config
    }

    /// Read every settings file again and use what changed. Mistakes keep the last
    /// good settings and are reported once.
    pub fn reload_all(&self) {
        let mut mistakes = Vec::new();
        match config::load(&look_file(&self.context)) {
            Ok(look) => {
                if *self.look.borrow() != look {
                    self.set_look(look);
                }
            }
            Err(error) => mistakes.push(error),
        }
        let menus = self.menus.borrow().clone();
        mistakes.extend(menus.iter().filter_map(|menu| menu.menu.reload().err()));
        mistakes.extend(self.checks.borrow().iter().filter_map(|check| check()));
        for mistake in &mistakes {
            if !self.mistakes.borrow().contains(mistake) {
                self.context
                    .notify("Settings not used", &mistake.to_string());
            }
        }
        self.mistakes.replace(mistakes);
    }

    /// Open a menu, or close it if it is open. Returns whether there is such a menu.
    pub fn toggle(self: &Rc<Self>, name: &str) -> bool {
        if self.current() == Some(name) {
            self.close();
            true
        } else {
            self.open(name)
        }
    }

    /// Open a menu in place of any other. Returns whether there is such a menu.
    pub fn open(self: &Rc<Self>, name: &str) -> bool {
        let Some(menu) = self.find(name) else {
            return false;
        };
        if self.current() == Some(menu.name) {
            return true;
        }
        // The key that led from one menu to the next may still be down.
        let held = match self.entry() {
            Some(_) => self.held.borrow().carry(Instant::now()),
            None => Held::default(),
        };
        self.close();
        self.held.replace(held);
        close_rofi();
        self.style.refresh(&self.look.borrow());
        menu.card.set_status("");
        menu.menu.opened();
        let hypr = self.context.hypr.as_ref();
        menu.window
            .show(hypr.map_or(DEFAULT_BAR_HEIGHT, |hypr| hypr.bar_height()));
        self.current.replace(Some(menu.clone()));
        let first = menu.menu.rows()[0].key().to_owned();
        self.select(&menu, &first);
        self.watch_layers();
        true
    }

    pub fn close(&self) {
        let Some(menu) = self.current.take() else {
            return;
        };
        if let Some(watch) = self.events.take() {
            watch.abort();
        }
        menu.window.hide();
        menu.menu.rows().iter().for_each(Row::reset);
        menu.menu.closed();
    }

    /// Close when another menu opens, so they never overlap. rofi and the Python
    /// popups take the keyboard too.
    fn watch_layers(self: &Rc<Self>) {
        let Some(Ok(events)) = self.context.hypr.as_ref().map(|hypr| hypr.events()) else {
            return;
        };
        let host = Rc::downgrade(self);
        let watch = glib::spawn_future_local(async move {
            if other_menu_opens(events).await == Ok(true)
                && let Some(host) = host.upgrade()
            {
                host.events.take(); // this is done, so closing needn't stop it
                host.close();
            }
        });
        self.events.replace(Some(watch));
    }

    fn select(&self, menu: &Entry, key: &str) {
        let rows = menu.menu.rows();
        // The selected row may have gone away.
        let key = rows
            .iter()
            .find(|row| row.key() == key)
            .unwrap_or(&rows[0])
            .key()
            .to_owned();
        for row in &rows {
            row.set_selected(row.key() == key);
            if row.key() != key {
                row.reset();
            }
        }
        menu.selected.replace(key);
    }

    fn activate(&self, menu: &Entry, row: &Row) {
        match row.activate() {
            Used::Done => {}
            Used::Say(text) => menu.card.set_status(&text),
            Used::GoBack => {
                self.close();
                self.context.go_home();
            }
        }
        if row.is_enabled() {
            return;
        }
        // Using it disabled it.
        let selected = menu.selected.borrow().clone();
        self.select(menu, &selected);
    }

    pub(crate) fn click(&self, row: &Row, presses: i32) {
        let Some(menu) = self.entry() else { return };
        // A double click must not count as the second press of a confirmation, and
        // clicking into an open entry must not submit it.
        if (presses > 1 && row.is_armed()) || row.is_typing() {
            return;
        }
        self.select(&menu, row.key());
        self.activate(&menu, row);
    }

    /// Handle a key press. Returns whether it was used.
    pub fn key(&self, key: Key, state: ModifierType) -> bool {
        let Some(menu) = self.entry() else {
            return false;
        };
        let rows = menu.menu.rows();
        let at = rows.iter().position(|row| row.is_selected()).unwrap_or(0);
        let row = &rows[at];
        match key {
            Key::Escape if row.is_typing() => {
                row.reset();
                menu.card.set_status("");
            }
            Key::Escape => self.close(),
            Key::Up => self.select(&menu, rows[(at + rows.len() - 1) % rows.len()].key()),
            Key::Down => self.select(&menu, rows[(at + 1) % rows.len()].key()),
            Key::Return | Key::KP_Enter => {
                if !self.press(key) {
                    self.activate(&menu, row);
                }
            }
            _ if row.is_typing() => return false,
            Key::Left => row.adjust(-1),
            Key::Right => row.adjust(1),
            _ => return self.use_letter(&menu, &rows, row, key, state),
        }
        true
    }

    /// Answer a confirmation with Y or N, or use the row with this letter.
    fn use_letter(
        &self,
        menu: &Entry,
        rows: &[Row],
        selected: &Row,
        key: Key,
        state: ModifierType,
    ) -> bool {
        let others = ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK;
        if state.intersects(others) {
            return false;
        }
        let key = key.to_lower();
        let letter = key.to_unicode();
        let repeated = self.press(key);
        if selected.is_armed() && matches!(letter, Some('y' | 'n')) {
            match letter {
                _ if repeated => {}
                Some('y') => self.activate(menu, selected),
                _ => selected.reset(),
            }
            return true;
        }
        let Some(row) = rows
            .iter()
            .find(|row| letter.is_some() && row.letter() == letter)
        else {
            return false;
        };
        // The letter alone never confirms, however often it is pressed.
        if row.is_enabled() && !repeated && !row.is_armed() {
            self.select(menu, row.key());
            self.activate(menu, row);
        }
        true
    }

    fn press(&self, key: Key) -> bool {
        self.held
            .borrow_mut()
            .press(key.into_glib(), Instant::now())
    }

    pub fn key_released(&self, key: Key) {
        self.held.borrow_mut().release(key.to_lower().into_glib());
    }
}

fn look_file(context: &Context) -> PathBuf {
    context.paths.config.join("look.toml")
}

/// Waits until another program's menu opens. False: Hyprland went away before that.
async fn other_menu_opens(events: UnixStream) -> Result<bool, glib::Error> {
    let connection = gio::Socket::from_fd(events.into())?.connection_factory_create_connection();
    let lines = gio::DataInputStream::new(&connection.input_stream());
    while let Some(line) = lines.read_line_future(glib::Priority::DEFAULT).await? {
        if is_other_menu(&line) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_other_menu(event: &[u8]) -> bool {
    // The Python popups use the library's default name, and deskd's have their own.
    matches!(event, b"openlayer>>rofi" | b"openlayer>>gtk4-layer-shell")
}

/// Close an open rofi menu, as `rofi -replace` does.
fn close_rofi() {
    let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let Ok(text) = fs::read_to_string(PathBuf::from(runtime).join("rofi.pid")) else {
        return;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return;
    };
    // The file can outlive rofi, and its number can then be another program's.
    let name = fs::read_to_string(format!("/proc/{pid}/comm"));
    if name.is_ok_and(|name| name.trim() == "rofi") {
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn after(events: &[u8]) -> bool {
        let (mut hyprland, socket) = UnixStream::pair().unwrap();
        hyprland.write_all(events).unwrap();
        drop(hyprland);
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| context.block_on(other_menu_opens(socket)))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn notices_other_menus() {
        assert!(after(b"openlayer>>waybar\nopenlayer>>rofi\n"));
        assert!(after(b"openlayer>>gtk4-layer-shell\n"));
        assert!(!after(
            b"openlayer>>deskd\nopenlayer>>waybar\ncloselayer>>rofi\n"
        ));
    }
}
