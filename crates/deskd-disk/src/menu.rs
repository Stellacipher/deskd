//! The disk menu.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::items::{Detail, Item, Items, Owner};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;
use deskd_ui::{gio, glib};

use crate::mounts::{DF, Mount, parse, percent};

/// How long a measured size counts. Measuring reads every folder.
const FRESH: Duration = Duration::from_secs(5 * 60);

pub struct DiskMenu {
    this: Weak<Self>,
    context: Context,
    /// With the size that was measured, for parts of a disk.
    mounts: RefCell<Vec<(Mount, Option<String>)>>,
    /// What was measured, by path, and when.
    known: RefCell<HashMap<String, (Instant, String)>>,
    /// Counts the openings, so that what is left of an earlier one doesn't matter.
    opening: Cell<u32>,
    /// What measures, to be stopped when the menu closes.
    running: RefCell<Vec<gio::Subprocess>>,
    items: OnceCell<Rc<Items>>,
}

impl Menu for DiskMenu {
    const NAME: &'static str = "disk";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 560;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| Self {
            this: this.clone(),
            context: context.clone(),
            mounts: RefCell::default(),
            known: RefCell::default(),
            opening: Cell::default(),
            running: RefCell::default(),
            items: OnceCell::new(),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let this: Weak<Self> = Rc::downgrade(self);
        let items = Items::new(card, &self.context, Self::NAME, "Disk", 300.0, this);
        let _ = self.items.set(items);
    }

    fn rows(&self) -> Vec<Row> {
        self.items().rows()
    }

    fn opened(&self) {
        self.items().reset();
        self.items().say("Loading…");
        self.opening.set(self.opening.get().wrapping_add(1));
        if let Some(menu) = self.this.upgrade() {
            glib::spawn_future_local(async move { menu.load().await });
        }
    }

    fn closed(&self) {
        self.opening.set(self.opening.get().wrapping_add(1)); // measure nothing more
        for program in self.running.take() {
            program.force_exit();
        }
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        self.items().key(key)
    }
}

impl Owner for DiskMenu {
    fn details(&self, _: &str) -> Vec<Detail> {
        Vec::new()
    }

    /// Shows what uses the space, in a terminal.
    fn opens(&self, path: &str) -> bool {
        if glib::find_program_in_path("ncdu").is_some() {
            self.context.leave_for_terminal(&["ncdu", "-x", path]);
        } else {
            self.items().say("Install ncdu to see what uses the space");
        }
        false
    }

    fn cancelled(&self) {}
}

impl DiskMenu {
    fn items(&self) -> &Items {
        self.items.get().expect("the menu is built")
    }

    async fn load(&self) {
        let opening = self.opening.get();
        let mounts = parse(&self.output(&DF).await);
        if self.opening.get() != opening {
            return;
        }
        self.items().say(if mounts.is_empty() {
            "Couldn't read the disks"
        } else {
            "Select one to see what uses its space"
        });
        self.known
            .borrow_mut()
            .retain(|_, (measured, _)| measured.elapsed() < FRESH);
        let mounts = mounts.into_iter().map(|mount| {
            let known = self.known.borrow();
            let size = known.get(&mount.path).filter(|_| mount.is_part);
            let size = size.map(|(_, size)| size.clone());
            (mount, size)
        });
        let mounts: Vec<_> = mounts.collect();
        let unknown = mounts
            .iter()
            .filter(|(mount, size)| mount.is_part && size.is_none());
        let unknown: Vec<String> = unknown.map(|(mount, _)| mount.path.clone()).collect();
        self.mounts.replace(mounts);
        self.show();
        if let Some(first) = self.items().first() {
            self.items().select(&first); // until now there was only Back
        }
        // One at a time, as they are parts of the same disk.
        for path in unknown {
            self.measure(path).await;
            if self.opening.get() != opening {
                return;
            }
        }
    }

    /// Measure a part of a disk, file by file.
    async fn measure(&self, path: String) {
        let opening = self.opening.get();
        // Folders that can't be read are left out.
        let text = self.output(&["du", "-sxh", "--", &path]).await;
        if self.opening.get() != opening {
            return;
        }
        let used = text.split_whitespace().next();
        if let Some(used) = used {
            let size = (Instant::now(), used.to_owned());
            self.known.borrow_mut().insert(path.clone(), size);
        }
        let used = used.unwrap_or("?").to_owned();
        for (mount, measured) in &mut *self.mounts.borrow_mut() {
            if mount.path == path {
                measured.replace(used.clone());
            }
        }
        self.show();
    }

    fn show(&self) {
        let mounts = self.mounts.borrow();
        let items = mounts.iter().map(|(mount, measured)| {
            let Mount {
                size, used, free, ..
            } = mount;
            let info = match measured {
                Some(used) => match percent(used, size) {
                    Some(part) => format!("{used} of {size}, {part}   {free} free"),
                    None => format!("{used}   {free} free"),
                },
                None if mount.is_part => "measuring…".into(),
                None => format!("{used} of {size}, {}   {free} free", mount.part),
            };
            Item {
                key: mount.path.clone(),
                name: clean(&mount.path),
                mark: String::new(),
                info,
            }
        });
        let items = items.collect();
        self.items().set(items);
    }

    /// What a program prints, or nothing if it is stopped.
    async fn output(&self, words: &[&str]) -> String {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
        let Ok(program) = gio::Subprocess::newv(&words, flags) else {
            return String::new();
        };
        self.running.borrow_mut().push(program.clone());
        let output = program.communicate_utf8_future(None).await;
        self.running.borrow_mut().retain(|other| *other != program);
        let (text, _) = output.unwrap_or_default();
        text.map(Into::into).unwrap_or_default()
    }
}
