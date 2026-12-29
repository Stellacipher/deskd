//! Holds every menu and shows one at a time.

use std::cell::{Cell, RefCell};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Instant;
use std::{env, fs};

use deskd_core::config::{self, ConfigError};
use deskd_core::hypr::Hypr;
use gtk4::gdk::{Key, ModifierType};
use gtk4::gio;
use gtk4::glib::{self, translate::IntoGlib};
use gtk4::prelude::*;

use crate::keys::Held;
use crate::list::scroll_to;
use crate::look::Look;
use crate::menu::{Arrow, Card, Context, HOME, Menu, Press};
use crate::rows::{Row, Used};
use crate::style::Style;
use crate::window::{MenuWindow, first_screen};

const OTHER_SHORTCUTS: ModifierType = ModifierType::CONTROL_MASK
    .union(ModifierType::ALT_MASK)
    .union(ModifierType::SUPER_MASK);
/// The bar's height when Hyprland can't be asked.
const DEFAULT_BAR_HEIGHT: i32 = 29;

pub struct Host {
    context: Context,
    /// As of the last opening.
    place: Cell<Place>,
    look: RefCell<Look>,
    style: Style,
    menus: RefCell<Vec<Rc<Entry>>>,
    current: RefCell<Option<Rc<Entry>>>,
    /// The menus that led to the open one, for Back.
    parents: RefCell<Vec<String>>,
    held: RefCell<Held>,
    events: RefCell<Option<glib::JoinHandle<()>>>,
    /// The mistakes in settings files that were reported and are still there.
    mistakes: RefCell<Vec<ConfigError>>,
    checks: RefCell<Vec<Check>>,
    look_followers: RefCell<Vec<LookFollower>>,
}

/// Gets every look that is used.
type LookFollower = Box<dyn Fn(&Look)>;

/// Finds the mistake in a settings file that no menu reads.
type Check = Box<dyn Fn() -> Option<ConfigError>>;

/// A menu with its window.
struct Entry {
    name: &'static str,
    menu: Box<dyn AnyMenu>,
    window: MenuWindow,
    card: Card,
    selected: RefCell<String>,
    /// The row that looks selected. It may not be one of the menu's rows anymore.
    marked: RefCell<Option<Row>>,
}

/// A menu of any type, with the settings it has now.
trait AnyMenu {
    fn rows(&self) -> Vec<Row>;
    fn opened(&self);
    fn closed(&self);
    fn first(&self) -> Option<String>;
    fn searched(&self, text: &str);
    fn can_search(&self) -> bool;
    fn found(&self) -> Option<String>;
    fn captured(&self, press: &Press) -> bool;
    fn key(&self, row: Option<&Row>, key: Key) -> bool;
    fn beside(&self, row: &Row, arrow: Arrow) -> Option<String>;
    fn moved_to(&self, row: &Row);
    fn opened_for(&self, what: &str) -> bool;
    fn wheel(&self, by: i32);
    fn fit(&self, look: &Look);
    fn reload(&self) -> Result<(), ConfigError>;
}

/// The screen that menus open on.
#[derive(Clone, Copy)]
struct Place {
    width: i32,
    height: i32,
    /// The space that the bar takes at the top.
    bar_height: i32,
}

impl Place {
    fn now(hypr: Option<&Hypr>) -> Self {
        let (screen, bar_height) = hypr.map_or((None, DEFAULT_BAR_HEIGHT), Hypr::place);
        let (width, height) =
            screen.map_or_else(first_screen, |screen| (screen.width, screen.height));
        Self {
            width,
            height,
            bar_height,
        }
    }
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

    fn first(&self) -> Option<String> {
        self.menu.first()
    }

    fn searched(&self, text: &str) {
        self.menu.searched(text);
    }

    fn can_search(&self) -> bool {
        self.menu.can_search()
    }

    fn found(&self) -> Option<String> {
        self.menu.found()
    }

    fn captured(&self, press: &Press) -> bool {
        self.menu.captured(press)
    }

    fn key(&self, row: Option<&Row>, key: Key) -> bool {
        self.menu.key(row, key)
    }

    fn beside(&self, row: &Row, arrow: Arrow) -> Option<String> {
        self.menu.beside(row, arrow)
    }

    fn moved_to(&self, row: &Row) {
        self.menu.moved_to(row);
    }

    fn opened_for(&self, what: &str) -> bool {
        self.menu.opened_for(what)
    }

    fn wheel(&self, by: i32) {
        self.menu.wheel(by);
    }

    fn fit(&self, look: &Look) {
        self.menu.fit(look);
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
        let host = Rc::new(Self {
            place: Cell::new(Place::now(context.hypr.as_ref())),
            context,
            look: RefCell::new(look),
            style,
            menus: RefCell::default(),
            current: RefCell::default(),
            parents: RefCell::default(),
            held: RefCell::default(),
            events: RefCell::default(),
            mistakes: RefCell::default(),
            checks: RefCell::default(),
            look_followers: RefCell::default(),
        });
        host.context.set_host(&host);
        host
    }

    /// Build a menu, hidden.
    pub fn add<M: Menu>(self: &Rc<Self>) {
        let file = self.context.paths.config.join(format!("{}.toml", M::NAME));
        let config: Option<M::Config> = config::load(&file).ok();
        let menu = M::new(&self.context, config.clone().unwrap_or_default());
        let config = RefCell::new(config);

        let look = self.look.borrow();
        let window = MenuWindow::new(look.menus.edge, M::ALONG, M::WIDTH, M::PART);
        let card = Card::new(window.content.clone(), Rc::downgrade(self));
        menu.build(&card);
        self.style.add(M::CSS);
        self.style.refresh(&look);
        window.resize(&look, self.place.get().width);
        menu.fit(&look);
        self.connect(&window);
        window.prepare();
        self.menus.borrow_mut().push(Rc::new(Entry {
            name: M::NAME,
            menu: Box::new(Loaded { menu, file, config }),
            window,
            card,
            selected: RefCell::default(),
            marked: RefCell::default(),
        }));
    }

    fn connect(self: &Rc<Self>, menu: &MenuWindow) {
        let window = &menu.window;
        let keys = gtk4::EventControllerKey::new();
        // Before GTK uses the arrow keys to move the focus.
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let host = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, code, held| {
            let press = Press { key, code, held };
            host.upgrade().is_some_and(|host| host.press(&press)).into()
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

        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let host = Rc::downgrade(self);
        wheel.connect_scroll(move |_, _, by| {
            if let Some(open) = host.upgrade().and_then(|host| host.entry()) {
                open.menu.wheel(if by > 0.0 { 1 } else { -1 });
            }
            glib::Propagation::Proceed
        });
        window.add_controller(wheel);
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
        self.look_at_screen();
        let width = self.place.get().width;
        for menu in &*self.menus.borrow() {
            menu.window.resize(&look, width);
            menu.menu.fit(&look);
        }
        for follower in &*self.look_followers.borrow() {
            follower(&look);
        }
        self.look.replace(look);
        self.fit();
    }

    pub fn look(&self) -> Look {
        self.look.borrow().clone()
    }

    /// Use changed theme colors.
    pub fn refresh_style(&self) {
        self.style.refresh(&self.look.borrow());
    }

    /// Size the open menu's lists.
    pub(crate) fn fit(&self) {
        if let Some(open) = self.entry() {
            let look = self.look();
            open.menu.fit(&look);
            let place = self.place.get();
            open.card.fit(&look, place.height - place.bar_height);
        }
    }

    /// Ask Hyprland where menus open. Drawing waits for it, so this is only for when that
    /// may have changed.
    fn look_at_screen(&self) {
        self.place.set(Place::now(self.context.hypr.as_ref()));
    }

    /// Pass on every new look, starting with the one in look.toml now.
    pub fn follow_look(&self, follower: impl Fn(&Look) + 'static) {
        if let Ok(look) = Look::load(&self.context.paths) {
            follower(&look);
        }
        self.look_followers.borrow_mut().push(Box::new(follower));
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

    /// Open a menu in place of any other. It can follow the menus that lead to it, as in
    /// `control/settings/theme`. Returns whether there is such a menu.
    pub fn open(self: &Rc<Self>, path: &str) -> bool {
        let mut parents: Vec<String> = path.split('/').map(str::to_owned).collect();
        let name = parents.pop().unwrap_or_default();
        let found = self.show(&name);
        if found {
            self.parents.replace(parents);
        }
        found
    }

    /// Open a menu with this row selected, or for something else that it knows.
    pub fn open_at(self: &Rc<Self>, path: &str, row: &str) -> bool {
        let found = self.open(path);
        if found && !self.entry().is_some_and(|open| open.menu.opened_for(row)) {
            self.select_key(row);
        }
        found
    }

    /// Open a menu from the open one.
    pub(crate) fn go_to(self: &Rc<Self>, name: &str) {
        let mut path = self.parents.borrow().clone();
        path.extend(self.current().map(str::to_owned));
        path.push(name.to_owned());
        self.open_or_tell(&path.join("/"));
    }

    fn open_or_tell(self: &Rc<Self>, path: &str) {
        if !self.open(path) {
            self.close();
            let name = path.rsplit('/').next().unwrap_or(path);
            self.context
                .notify("deskd", &format!("There is no menu \"{name}\""));
        }
    }

    fn go_back(self: &Rc<Self>) {
        let from = self.current();
        let mut path = self.parents.borrow().clone();
        if path.is_empty() {
            path.push(HOME.to_owned());
        }
        self.open_or_tell(&path.join("/"));
        if let Some(from) = from {
            self.select_key(from);
        }
    }

    fn show(self: &Rc<Self>, name: &str) -> bool {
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
        self.look_at_screen();
        let place = self.place.get();
        menu.window.resize(&self.look.borrow(), place.width);
        self.current.replace(Some(menu.clone()));
        self.set_search(&menu, "");
        menu.menu.opened();
        let host = Rc::downgrade(self);
        menu.window.show(place.bar_height, move || {
            if let Some(host) = host.upgrade() {
                host.fit();
                host.scroll_to_selected();
            }
        });
        let first = menu.menu.first().unwrap_or_default();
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

    /// Close when another menu opens, so they never overlap: rofi takes the keyboard too.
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
        let found = rows.iter().find(|row| row.key() == key).or(rows.first());
        if let Some(old) = menu.marked.replace(found.cloned())
            && found != Some(&old)
        {
            old.set_selected(false);
            old.reset();
        }
        let key = found.map(|row| row.key().to_owned()).unwrap_or_default();
        for row in &rows {
            row.set_selected(row.key() == key);
            if row.key() != key {
                row.reset();
            }
        }
        menu.selected.replace(key);
    }

    /// Select a row of the open menu, and scroll to it.
    pub(crate) fn select_key(&self, key: &str) {
        if let Some(menu) = self.entry() {
            self.select(&menu, key);
            self.scroll_to_selected();
        }
    }

    /// Select a row of the open menu, without scrolling to it.
    pub(crate) fn mark(&self, key: &str) {
        if let Some(menu) = self.entry() {
            self.select(&menu, key);
        }
    }

    pub(crate) fn rows_changed(&self) {
        if let Some(menu) = self.entry() {
            let selected = menu.selected.borrow().clone();
            self.select(&menu, &selected);
        }
    }

    fn scroll_to_selected(&self) {
        let rows = self.entry().map(|menu| menu.menu.rows());
        let mut rows = rows.into_iter().flatten();
        if let Some(row) = rows.find(|row| row.is_selected()) {
            scroll_to(row.widget().upcast_ref());
        }
    }

    pub(crate) fn show_again(&self) {
        self.look_at_screen(); // it can be another one now
        if let Some(menu) = self.entry() {
            menu.window.window.set_visible(false);
            menu.window.window.set_visible(true);
        }
    }

    pub(crate) fn focus_selected(&self) {
        let Some(menu) = self.entry() else { return };
        GtkWindowExt::set_focus(&menu.window.window, None::<&gtk4::Widget>);
        let rows = menu.menu.rows();
        if let Some(row) = rows.iter().find(|row| row.is_selected()) {
            row.focus();
        }
    }

    /// Take the keys away from an entry that isn't selected any more, or give them back.
    fn move_focus(&self, menu: &Entry, to: &Row) {
        let focus = GtkWindowExt::focus(&menu.window.window);
        if to.takes_text() || focus.is_some_and(|focus| focus.is::<gtk4::Text>()) {
            self.focus_selected();
            to.go_on_typing();
        }
    }

    fn set_search(&self, menu: &Entry, text: &str) {
        if menu.card.searching().is_some() {
            menu.card.set_search(text);
            menu.menu.searched(text);
            self.select(menu, &menu.menu.found().unwrap_or_default());
        }
    }

    /// Add a key to the search. Returns whether it was one for it.
    fn search(&self, menu: &Entry, rows: &[Row], key: Key, state: ModifierType) -> bool {
        let Some(mut text) = menu.card.searching().filter(|_| menu.menu.can_search()) else {
            return false;
        };
        if state.intersects(OTHER_SHORTCUTS) {
            return false;
        }
        let letter = key.to_unicode().filter(|letter| !letter.is_control());
        match (key, letter) {
            (Key::BackSpace, _) => {
                if text.pop().is_none() {
                    return true;
                }
            }
            (Key::Escape, _) if text.is_empty() => return false,
            (Key::Escape, _) => text.clear(),
            (_, Some(' ')) if text.is_empty() => return false,
            // Answers a question.
            (_, Some('y' | 'Y' | 'n' | 'N')) if rows.iter().any(Row::is_armed) => return false,
            (_, Some(letter)) => text.push(letter),
            _ => return false,
        }
        self.set_search(menu, &text);
        true
    }

    fn activate(self: &Rc<Self>, menu: &Entry, row: &Row) {
        match row.activate() {
            Used::Done => {}
            Used::Say(text) => menu.card.set_status(&text),
            Used::GoBack => self.go_back(),
        }
        if row.is_enabled() || self.current() != Some(menu.name) {
            return;
        }
        // Using it disabled it.
        let selected = menu.selected.borrow().clone();
        self.select(menu, &selected);
    }

    pub(crate) fn click(self: &Rc<Self>, row: &Row, presses: i32) {
        let Some(menu) = self.entry() else { return };
        // A double click must not count as the second press of a confirmation, and
        // clicking into an open entry must not submit it.
        if (presses > 1 && row.is_armed()) || row.takes_text() {
            return;
        }
        self.select(&menu, row.key());
        self.move_focus(&menu, row);
        menu.menu.moved_to(row);
        if !row.has_buttons() {
            self.activate(&menu, row);
        }
    }

    /// Handle a key press from the keyboard. Returns whether it was used.
    pub fn press(self: &Rc<Self>, press: &Press) -> bool {
        self.entry().is_some_and(|open| open.menu.captured(press))
            || self.key(press.key, press.held)
    }

    /// Handle a key press that no menu captures. Returns whether it was used.
    pub fn key(self: &Rc<Self>, key: Key, state: ModifierType) -> bool {
        let Some(menu) = self.entry() else {
            return false;
        };
        let rows = menu.menu.rows();
        let at = rows.iter().position(|row| row.is_selected()).unwrap_or(0);
        let row = rows.get(at);
        let typing = row.is_some_and(Row::is_typing)
            || GtkWindowExt::focus(&menu.window.window)
                .is_some_and(|focus| focus.is::<gtk4::Text>());
        if !typing && self.search(&menu, &rows, key, state) {
            return true;
        }
        let arrow = match key {
            Key::Up => Some(Arrow::Up),
            Key::Down => Some(Arrow::Down),
            Key::Left if !typing => Some(Arrow::Left),
            Key::Right if !typing => Some(Arrow::Right),
            _ => None,
        };
        if let (Some(row), Some(arrow)) = (row, arrow)
            && let Some(to) = menu.menu.beside(row, arrow)
        {
            self.select_key(&to);
            return true;
        }
        if (!typing || key == Key::Escape) && menu.menu.key(row, key) {
            return true;
        }
        let Some(row) = row else {
            let escape = key == Key::Escape;
            if escape {
                self.close();
            }
            return escape;
        };
        match key {
            Key::Escape if row.is_typing() => {
                row.reset();
                menu.card.set_status("");
            }
            Key::Escape => self.close(),
            Key::Up | Key::Down => {
                let by = if key == Key::Up { rows.len() - 1 } else { 1 };
                let to = &rows[(at + by) % rows.len()];
                self.select_key(to.key());
                self.move_focus(&menu, to);
                menu.menu.moved_to(to);
            }
            Key::Return | Key::KP_Enter => {
                if !self.hold(key) {
                    self.activate(&menu, row);
                }
            }
            _ if typing => return false,
            Key::Left => row.adjust(-1),
            Key::Right => row.adjust(1),
            _ => return self.use_letter(&menu, &rows, row, key, state),
        }
        true
    }

    /// Answer a confirmation with Y or N, or use the row with this letter.
    fn use_letter(
        self: &Rc<Self>,
        menu: &Entry,
        rows: &[Row],
        selected: &Row,
        key: Key,
        state: ModifierType,
    ) -> bool {
        if state.intersects(OTHER_SHORTCUTS) {
            return false;
        }
        let key = key.to_lower();
        let letter = key.to_unicode();
        let repeated = self.hold(key);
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

    /// Note that a key is down. Returns whether it already was.
    pub(crate) fn hold(&self, key: Key) -> bool {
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
    event == b"openlayer>>rofi"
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
        assert!(!after(
            b"openlayer>>deskd\nopenlayer>>waybar\ncloselayer>>rofi\n"
        ));
    }
}
