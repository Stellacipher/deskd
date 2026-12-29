//! The keybinds menu. Typing searches, and a bind opens to show what can be done with it.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gdk::{Key, ModifierType};
use deskd_ui::glib::translate::IntoGlib;
use deskd_ui::gtk4::Label;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::items::{Detail, Item, Items, Owner};
use deskd_ui::jobs::{Newest, Timer, after};
use deskd_ui::menu::{Card, Context, Menu, Press};
use deskd_ui::rows::{Row, info_label};
use deskd_ui::{gdk, gio, glib};
use futures_channel::oneshot;

use crate::binds::{
    Bind, CUSTOM, Changes, Keys, Line, Mod, Number, combo, effective, listed, pretty, section_name,
};
use crate::editor::{Action, Choice, Editor, User};
use crate::store::{Store, declared};

/// Ends just before keybinds.lua restores normal binds by itself.
const CAPTURE_TIME: Duration = Duration::from_millis(9500);
const PAUSE: &str = r#"require("deskd.keybinds").capture()"#;
const CHECK_PAUSED: &str =
    r#"if hl.get_current_submap() ~= "capture" then error("not paused") end"#;
const GO_ON: &str = r#"require("deskd.keybinds").release()"#;

const ALL: &str = "all";
const MOD_ROW: &str = "mod";
const ADD_ROW: &str = "add";

pub struct KeybindsMenu {
    this: Weak<Self>,
    context: Context,
    store: Store,
    /// None: Hyprland's list wasn't found.
    declared: RefCell<Option<Vec<Bind>>>,
    changes: RefCell<Changes>,
    search: RefCell<String>,
    /// What the user is being asked about.
    action: RefCell<Option<glib::JoinHandle<()>>>,
    saving: Cell<bool>,
    /// Applies changes of the file, one after the other.
    syncs: Rc<Newest<(Store, Changes), anyhow::Result<()>>>,
    capture: RefCell<Option<Capture>>,
    section: Row,
    items: OnceCell<Rc<Items>>,
}

/// Waits for keys to assign.
struct Capture {
    answer: oneshot::Sender<Option<Keys>>,
    hint: Label,
    _timeout: Timer,
}

/// Something to do that may need answers.
enum Task {
    Change(Action, Bind),
    Add,
    ChangeMod(Mod),
}

impl Menu for KeybindsMenu {
    const NAME: &'static str = "keybinds";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 680;
    type Config = Changes;

    fn new(context: &Context, changes: Changes) -> Rc<Self> {
        let store = Store::new(context.paths.clone(), context.hypr.clone());
        let menu = Rc::new_cyclic(|this: &Weak<Self>| {
            let (relist, synced) = (this.clone(), this.clone());
            Self {
                this: this.clone(),
                context: context.clone(),
                store,
                declared: RefCell::default(),
                changes: RefCell::default(),
                search: RefCell::default(),
                action: RefCell::default(),
                saving: Cell::default(),
                syncs: Newest::new(
                    |(store, changes)| store.sync(&changes),
                    move |result| {
                        if let (Err(error), Some(menu)) = (result, synced.upgrade()) {
                            let error = clean(&format!("{error:#}"));
                            menu.context.notify("Keybinds not applied", &error);
                        }
                    },
                ),
                capture: RefCell::default(),
                section: Row::choice("section", "Section", None, move |_| {
                    if let Some(menu) = relist.upgrade() {
                        menu.relist();
                    }
                }),
                items: OnceCell::new(),
            }
        });
        // With a mistake in the file, Hyprland keeps what it had.
        if menu.store.load().is_ok() {
            menu.config_changed(changes);
        }
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.search();
        card.add(&self.section);
        let this: Weak<Self> = Rc::downgrade(self);
        let items = Items::new(card, &self.context, Self::NAME, "Keybinds", 480.0, this);
        let _ = self.items.set(items);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.section.clone()];
        rows.extend(self.items().rows());
        rows
    }

    fn opened(&self) {
        self.items().reset();
        if self.saving.get() {
            return; // it may still be undone
        }
        self.declared.replace(declared().ok());
        let declared = self.declared.borrow();
        let mut groups: Vec<&str> = declared.iter().flatten().map(Bind::group).collect();
        groups.push(CUSTOM);
        groups.sort_unstable();
        groups.dedup();
        let options = groups
            .iter()
            .map(|group| (group.to_string(), section_name(group)));
        let all = (ALL.to_owned(), "All".to_owned());
        let options = [all].into_iter().chain(options).collect();
        self.section.set_options(options, ALL);
        drop(declared);
        self.relist();
    }

    fn closed(&self) {
        self.cancel();
    }

    fn config_changed(&self, changes: Changes) {
        let is_new = self.changes.replace(changes.clone()) != changes;
        if !self.saving.get() {
            self.syncs.start((self.store.clone(), changes));
        }
        if is_new && self.context.is_open(Self::NAME) && self.action.borrow().is_none() {
            self.relist();
        }
    }

    fn searched(&self, text: &str) {
        self.search.replace(text.to_owned());
        self.relist();
        let found = self.found().is_some() || text.is_empty();
        if self.declared.borrow().is_some() {
            self.items().say(if found { "" } else { "Nothing found" });
        }
    }

    fn found(&self) -> Option<String> {
        let is_searching = !self.search.borrow().is_empty();
        is_searching.then(|| self.items().first()).flatten()
    }

    fn can_search(&self) -> bool {
        !self.items().is_asking() && !self.saving.get()
    }

    fn captured(&self, press: &Press) -> bool {
        let is_capturing = self.capture.borrow().is_some();
        if is_capturing && !self.context.is_repeat(press.key) {
            self.take_keys(press);
        }
        is_capturing
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        self.items().key(key)
    }
}

impl Owner for KeybindsMenu {
    fn details(&self, key: &str) -> Vec<Detail> {
        let mod_key = self.changes.borrow().mod_key;
        let action = |id: &str, text: &str, confirm, task: Box<dyn Fn() -> Task>| {
            let (menu, item) = (self.this.clone(), key.to_owned());
            let id = format!("{key}/{id}");
            let row = Row::action(&id, text, None, confirm, move || {
                if let Some(menu) = menu.upgrade() {
                    menu.start(&item, task());
                }
            });
            Detail::from(row)
        };
        if key == MOD_ROW {
            let rows = Mod::ALL.map(|to| {
                let mark = if to == mod_key { "✓" } else { " " };
                let text = format!("{mark} {}", to.name());
                action(
                    to.keys(),
                    &text,
                    None,
                    Box::new(move || Task::ChangeMod(to)),
                )
            });
            return rows.into();
        }
        let binds = self.binds();
        let Some(bind) = binds.iter().find(|bind| bind.id == key) else {
            return Vec::new();
        };
        let changes = self.changes.borrow();
        let custom = Number::of(key).and_then(|number| changes.custom.get(&number));
        let about = if let Some(custom) = custom {
            clean(&custom.command)
        } else if bind.readonly {
            "Set in hyprland.lua, and can't be changed here".into()
        } else {
            format!("Default: {}", pretty(&bind.default, mod_key))
        };
        let actions = Action::all_for(bind).into_iter().map(|what| {
            let confirm = (what == Action::Delete).then_some("Delete this command?");
            let bind = bind.clone();
            let task = Box::new(move || Task::Change(what, bind.clone()));
            action(what.text(), what.text(), confirm, task)
        });
        [Detail::note(&about)].into_iter().chain(actions).collect()
    }

    fn opens(&self, key: &str) -> bool {
        if self.saving.get() {
            return false;
        }
        self.items().say("");
        if key == ADD_ROW {
            self.start(key, Task::Add);
            return false;
        }
        true
    }

    fn cancelled(&self) {
        self.cancel();
        self.items().close();
    }
}

impl KeybindsMenu {
    fn items(&self) -> &Items {
        self.items.get().expect("the menu is built")
    }

    fn binds(&self) -> Vec<Bind> {
        let declared = self.declared.borrow();
        effective(
            declared.as_deref().unwrap_or_default(),
            &self.changes.borrow(),
        )
    }

    /// List the binds from the top, as others may be wanted.
    fn relist(&self) {
        let items = self.items();
        items.clear();
        if self.declared.borrow().is_none() {
            items.say("No keybind list found. Reload Hyprland and try again");
            return;
        }
        let section = self.section.value();
        let group = Some(section.as_str()).filter(|section| *section != ALL);
        let (search, mod_key) = (self.search.borrow(), self.changes.borrow().mod_key);
        let item = |key: &str, name: &str, info: &str| Item {
            key: key.into(),
            name: name.into(),
            mark: String::new(),
            info: info.into(),
        };
        let mut list = Vec::new();
        if search.is_empty() {
            if group.is_none() {
                list.push(item(MOD_ROW, "Mod key", mod_key.name()));
            }
            if group.is_none_or(|group| group == CUSTOM) {
                list.push(item(ADD_ROW, "Add a command", ""));
            }
        }
        for bind in listed(&self.binds(), mod_key, group, &search) {
            let mut name = clean(&bind.name);
            if group.is_none() {
                name = format!("{}: {name}", section_name(bind.group()));
            }
            let note = if bind.readonly {
                "read-only   "
            } else if bind.off {
                "off   "
            } else if bind.keys != bind.default {
                "changed   "
            } else {
                ""
            };
            let keys = clean(&pretty(&bind.keys, mod_key));
            list.push(item(&bind.id, &name, &format!("{note}{keys}")));
        }
        items.set(list);
    }

    // Doing something, one question at a time

    fn start(&self, key: &str, task: Task) {
        self.cancel();
        let (Some(menu), Some(declared)) = (self.this.upgrade(), self.declared.borrow().clone())
        else {
            return;
        };
        let editor = Editor {
            declared,
            changes: self.changes.borrow().clone(),
            user: Questions {
                menu: menu.clone(),
                key: key.to_owned(),
            },
        };
        let key = key.to_owned();
        self.action
            .replace(Some(glib::spawn_future_local(async move {
                let end = match task {
                    Task::Change(action, bind) => editor.run(action, &bind).await,
                    Task::Add => editor.add().await,
                    Task::ChangeMod(to) => editor.change_mod(to).await,
                };
                menu.action.take();
                menu.finish(&key, end);
            })));
    }

    fn finish(&self, key: &str, end: Option<String>) {
        self.items().close();
        if self.context.is_open(Self::NAME) {
            self.relist();
            self.items().select(key);
        }
        if let Some(end) = end {
            self.items().report(&clean(&end));
        }
    }

    /// Drop what is being asked. Saving has to finish, though.
    fn cancel(&self) {
        self.end_capture();
        if !self.saving.get()
            && let Some(action) = self.action.take()
        {
            action.abort();
        }
    }

    // Capturing keys

    fn eval(&self, lua: &str) -> bool {
        let hypr = self.context.hypr.as_ref();
        hypr.is_some_and(|hypr| hypr.eval(lua).is_ok())
    }

    fn end_capture(&self) -> Option<oneshot::Sender<Option<Keys>>> {
        let capture = self.capture.take()?;
        self.eval(GO_ON);
        Some(capture.answer)
    }

    fn take_keys(&self, press: &Press) {
        let Some(name) = key_name(press) else {
            return;
        };
        let mod_key = self.changes.borrow().mod_key;
        let held = [
            ("SUPER", ModifierType::SUPER_MASK),
            ("CTRL", ModifierType::CONTROL_MASK),
            ("ALT", ModifierType::ALT_MASK),
            ("SHIFT", ModifierType::SHIFT_MASK),
        ];
        let held = held.iter().filter(|(_, bit)| press.held.contains(*bit));
        let held: Vec<&str> = held.map(|(name, _)| *name).collect();
        let keys = combo(mod_key, &held, &name);
        if keys.is_some() || (name == "Escape" && held.is_empty()) {
            if let Some(answer) = self.end_capture() {
                let _ = answer.send(keys);
            }
        } else if let Some(capture) = &*self.capture.borrow() {
            let name = mod_key.name();
            let hint = format!("That needs {name} too. Try again, or Esc to cancel");
            capture.hint.set_text(&hint);
        }
    }
}

/// Asks below an item.
struct Questions {
    menu: Rc<KeybindsMenu>,
    key: String,
}

impl User for Questions {
    async fn choose(&self, question: &str, choices: &[Choice]) -> Option<Choice> {
        let (answer, answered) = answer();
        let rows = choices.iter().map(|&choice| {
            let (key, answer) = (format!("{}/{}", self.key, choice.text()), answer.clone());
            let letter = Some(choice.letter());
            Row::action(&key, choice.text(), letter, None, move || answer(choice)).into()
        });
        let details = [Detail::question(&clean(question))].into_iter().chain(rows);
        let items = self.menu.items();
        items.ask(&self.key, details.collect(), true);
        answered.await.ok()
    }

    async fn text(&self, what: &str, now: &str) -> Option<Line> {
        let (answer, answered) = answer();
        let key = format!("{}/{what}", self.key);
        let entry = Row::entry(&key, what, now, false, move |text| answer(text.to_owned()));
        self.menu.items().ask(&self.key, vec![entry.into()], true);
        let text = answered.await.ok()?;
        // Tabs separate the fields of the file that Hyprland gets.
        Line::try_from(text.trim().replace('\t', " ")).ok()
    }

    async fn keys(&self, name: &str) -> Option<Keys> {
        let menu = &self.menu;
        // Without this, pressing keys in use would run what they are bound to.
        if !(menu.eval(PAUSE) && menu.eval(CHECK_PAUSED)) {
            menu.eval(GO_ON);
            menu.items()
                .say("Hyprland didn't pause its keybinds, so nothing was changed");
            return None;
        }
        let mod_key = menu.changes.borrow().mod_key.name();
        let hint = info_label(&format!("Include {mod_key}. Esc cancels"));
        hint.set_xalign(0.0);
        hint.add_css_class("mn-about");
        let (answer, answered) = oneshot::channel();
        let late = Rc::downgrade(menu);
        let timeout = after(CAPTURE_TIME, move || {
            if let Some(menu) = late.upgrade() {
                menu.items().say("No keys were pressed in time");
                if let Some(answer) = menu.end_capture() {
                    let _ = answer.send(None);
                }
            }
        });
        menu.capture.replace(Some(Capture {
            answer,
            hint: hint.clone(),
            _timeout: timeout,
        }));
        let question = Detail::question(&format!("Press the new keys for {}", clean(name)));
        let details = vec![question, Detail::Text(hint)];
        menu.items().ask(&self.key, details, true);
        answered.await.ok()?
    }

    async fn save(&self, changes: Changes) -> Result<(), String> {
        let menu = &self.menu;
        menu.saving.set(true);
        menu.items().close();
        menu.items().say("Saving…");
        let declared = menu.declared.borrow().clone().unwrap_or_default();
        let (store, new) = (menu.store.clone(), changes.clone());
        let result = gio::spawn_blocking(move || store.save(&new, &declared)).await;
        menu.saving.set(false);
        match result {
            Ok(Ok(())) => {
                menu.changes.replace(changes);
                Ok(())
            }
            Ok(Err(error)) => Err(format!("{error:#}")),
            Err(_) => Err("deskd failed; see its journal".into()),
        }
    }
}

/// Something that takes the first answer, and what waits for it.
fn answer<T: 'static>() -> (Rc<dyn Fn(T)>, oneshot::Receiver<T>) {
    let (sender, receiver) = oneshot::channel();
    let sender = Cell::new(Some(sender));
    let answer = move |answer| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(answer);
        }
    };
    (Rc::new(answer), receiver)
}

/// Hyprland's name for a key, without Shift applied: 1 and not exclam for Shift+1. None
/// for modifiers.
fn key_name(press: &Press) -> Option<String> {
    let places = gdk::Display::default().and_then(|display| display.map_keycode(press.code));
    let plain = places.into_iter().flatten().find_map(|(place, key)| {
        let is_plain = place.group() == 0 && place.level() == 0;
        is_plain.then_some(key)
    });
    let key = plain.unwrap_or(press.key);
    let name = key.name()?.to_string();
    if is_modifier(&name) {
        return None;
    }
    // GDK leaves out the prefix that Hyprland needs on media keys.
    let is_media = key.into_glib() >> 16 == 0x1008;
    Some(if is_media && !name.starts_with("XF86") {
        format!("XF86{name}")
    } else if name.chars().count() == 1 {
        name.to_uppercase()
    } else {
        name
    })
}

fn is_modifier(name: &str) -> bool {
    let sides = ["Super", "Control", "Alt", "Shift", "Meta", "Hyper"];
    let plain = name.strip_suffix("_L").or(name.strip_suffix("_R"));
    plain.is_some_and(|plain| sides.contains(&plain))
        || ["ISO_Level3_Shift", "Caps_Lock", "Num_Lock"].contains(&name)
}
