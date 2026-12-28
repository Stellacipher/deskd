//! Theme: the colors of the desktop. Choosing one uses it and keeps the menu open, to
//! try another.

use std::cell::OnceCell;
use std::rc::{Rc, Weak};

use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_ui::edge::Along;
use deskd_ui::jobs::Newest;
use deskd_ui::list::Picker;
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;

use crate::theme::{current, switch, themes};

type Wanted = (Paths, Option<Hypr>, String);

pub struct ThemeMenu {
    context: Context,
    picker: OnceCell<Picker>,
    switcher: Rc<Newest<Wanted, Result<(), String>>>,
    this: Weak<Self>,
}

impl Menu for ThemeMenu {
    const NAME: &'static str = "theme";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let menu = this.clone();
            Self {
                context: context.clone(),
                picker: OnceCell::new(),
                switcher: Newest::new(
                    |(paths, hypr, name): Wanted| {
                        switch(&paths, hypr.as_ref(), &name).map_err(|error| format!("{error:#}"))
                    },
                    move |result| {
                        if let Some(menu) = menu.upgrade() {
                            menu.switched(result);
                        }
                    },
                ),
                this: this.clone(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let _ = self.picker.set(Picker::new(card, true));
        self.list_themes();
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
        self.list_themes();
    }

    fn first(&self) -> Option<String> {
        current(&self.context.paths)
    }
}

impl ThemeMenu {
    fn list_themes(&self) {
        let Some(picker) = self.picker.get() else {
            return;
        };
        picker.list.clear();
        let mut found = match themes(&self.context.paths) {
            Ok(found) => Vec::from_iter(found),
            Err(problem) => {
                picker.status.set(&problem.to_string());
                return;
            }
        };
        if found.is_empty() {
            picker.status.set("No themes in themes.toml");
        }
        found.sort_by_key(|(_, theme)| theme.label.to_lowercase());
        for (name, theme) in found {
            // "Rosé Pine" is also found without the accent, by its name.
            let words = format!("{name} {}", theme.mode.name());
            let (menu, chosen) = (self.this.clone(), name.clone());
            let choose = move || {
                if let Some(menu) = menu.upgrade() {
                    menu.choose(&chosen);
                }
            };
            let row = Row::mark(&name, &theme.label, "", &words, None, choose);
            picker.list.add(&row);
        }
        self.show_mark();
    }

    fn show_mark(&self) {
        let current = current(&self.context.paths);
        let rows = self.picker.get().map(|picker| picker.list.all_rows());
        for row in rows.into_iter().flatten() {
            let is_current = current.as_deref() == Some(row.key());
            row.set_mark(if is_current { "✓" } else { "" });
        }
    }

    fn choose(&self, name: &str) {
        self.set_status("Switching…");
        let (paths, hypr) = (self.context.paths.clone(), self.context.hypr.clone());
        self.switcher.start((paths, hypr, name.to_owned()));
    }

    fn switched(&self, result: Result<(), String>) {
        self.context.refresh_style();
        self.show_mark();
        let problem = result.err().unwrap_or_default();
        self.set_status(&problem);
        if !problem.is_empty() && !self.context.is_open(Self::NAME) {
            self.context.notify("Theme", &problem);
        }
    }

    fn set_status(&self, text: &str) {
        if let Some(picker) = self.picker.get() {
            picker.status.set(text);
        }
    }
}
