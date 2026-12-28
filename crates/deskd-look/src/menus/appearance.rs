//! Appearance: the text size and the look of the menus. Changes show at once, in this
//! menu too. `follow` passes the text size on to apps.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use deskd_core::config::{self, Change, Value};
use deskd_core::look::{Animation, Look, Menus, Text};
use deskd_ui::edge::Along;
use deskd_ui::menu::{Card, Context, Menu, NoSettings, Status};
use deskd_ui::rows::{NumberSpec, Row};

pub struct AppearanceMenu {
    context: Context,
    /// The look that shows now.
    look: RefCell<Look>,
    size: Row,
    spacing: Row,
    corners: Row,
    opacity: Row,
    animation: Row,
    reset: Row,
    back: Row,
    status: OnceCell<Status>,
}

/// A row for whole numbers, going up and down by STEP.
fn number_row<const LOWEST: i64, const HIGHEST: i64, const STEP: i64>(
    menu: &Weak<AppearanceMenu>,
    (table, key): (&'static str, &'static str),
    text: &str,
) -> Row {
    let spec = NumberSpec {
        lowest: LOWEST as f64,
        highest: HIGHEST as f64,
        step: |value, by| {
            (value + f64::from(by) * STEP as f64).clamp(LOWEST as f64, HIGHEST as f64)
        },
        parse: |text| {
            let number = text.trim().parse::<i64>().ok()?;
            (LOWEST..=HIGHEST)
                .contains(&number)
                .then_some(number as f64)
        },
        show: |value| value.to_string(),
    };
    let menu = menu.clone();
    Row::number(key, text, spec, move |value| {
        if let Some(menu) = menu.upgrade() {
            menu.change(&[(table, key, (value as i64).into())]);
        }
    })
}

impl Menu for AppearanceMenu {
    const NAME: &'static str = "appearance";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 460;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|menu: &Weak<Self>| {
            let (animating, resetting) = (menu.clone(), menu.clone());
            Self {
                context: context.clone(),
                look: RefCell::default(),
                size: number_row::<12, 22, 1>(menu, ("text", "size"), "Text size"),
                spacing: number_row::<2, 16, 1>(menu, ("menus", "row_spacing"), "Row spacing"),
                corners: number_row::<0, 30, 2>(menu, ("menus", "corners"), "Rounded corners"),
                opacity: number_row::<50, 100, 5>(
                    menu,
                    ("menus", "opacity"),
                    "Background opacity %",
                ),
                animation: Row::choice("animation", "Opening animation", None, move |name| {
                    if let Some(menu) = animating.upgrade() {
                        menu.change(&[("menus", "animation", name.into())]);
                    }
                }),
                reset: Row::action(
                    "reset",
                    "Reset to defaults",
                    Some('r'),
                    Some("Reset all of these?"),
                    move || {
                        if let Some(menu) = resetting.upgrade() {
                            menu.reset_all();
                        }
                    },
                ),
                back: Row::back(),
                status: OnceCell::new(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.size);
        card.note("Also sets the font size of apps such as Files");
        for row in [&self.spacing, &self.corners, &self.opacity, &self.animation] {
            card.add(row);
        }
        let _ = self.status.set(card.status());
        card.add(&self.reset);
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let rows = [
            &self.size,
            &self.spacing,
            &self.corners,
            &self.opacity,
            &self.animation,
            &self.reset,
            &self.back,
        ];
        let rows = rows.into_iter().filter(|row| row.is_enabled());
        rows.cloned().collect()
    }

    /// Every new look comes by here, also from an edited file.
    fn fit(&self, look: &Look) {
        self.look.replace(look.clone());
        self.show();
    }
}

/// The keys that Reset removes.
const KEYS: [(&str, &str); 5] = [
    ("text", "size"),
    ("menus", "row_spacing"),
    ("menus", "corners"),
    ("menus", "opacity"),
    ("menus", "animation"),
];

impl AppearanceMenu {
    fn show(&self) {
        let look = self.look.borrow();
        self.size.set_number(look.text.size.get() as f64);
        self.spacing.set_number(look.menus.row_spacing.get() as f64);
        self.corners.set_number(look.menus.corners.get() as f64);
        self.opacity.set_number(look.menus.opacity.get() as f64);
        let options = Animation::ALL.map(|animation| {
            let name = animation.name();
            (name.to_owned(), name[..1].to_uppercase() + &name[1..])
        });
        self.animation
            .set_options(options.to_vec(), look.menus.animation.name());
        let edge = look.menus.edge;
        let default = Menus {
            edge,
            ..Menus::default()
        };
        self.reset
            .set_enabled(look.text != Text::default() || look.menus != default);
    }

    fn change(&self, values: &[(&str, &str, Value)]) {
        let changes = values.iter();
        self.save(changes.map(|(table, key, value)| (*table, *key, Change::Set(value.clone()))));
    }

    fn reset_all(&self) {
        self.save(
            KEYS.into_iter()
                .map(|(table, key)| (table, key, Change::Remove)),
        );
    }

    fn save<'a>(&self, changes: impl Iterator<Item = (&'a str, &'a str, Change)>) {
        let changes: Vec<_> = changes.collect();
        let saved = config::edit(&Look::file(&self.context.paths), &changes);
        if let Some(status) = self.status.get() {
            status.set(&match &saved {
                Ok(()) => String::new(),
                Err(problem) => format!("Not saved: {problem}"),
            });
        }
        self.context.reload();
        self.show(); // what it was before, if it wasn't saved
    }
}
