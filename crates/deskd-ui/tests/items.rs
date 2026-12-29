//! A list whose items open. Run by scripts/test-headless.sh.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use deskd_testing::{Desk, find};
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::{self as gtk, prelude::*};
use deskd_ui::items::{Detail, Item, Items, Owner};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;
use serde_json::json;

struct Pets {
    this: Weak<Self>,
    context: Context,
    items: OnceCell<Rc<Items>>,
    /// What can be done with each.
    offers: RefCell<Vec<&'static str>>,
    log: RefCell<Vec<String>>,
}

thread_local! {
    static MENU: OnceCell<Rc<Pets>> = const { OnceCell::new() };
}

impl Pets {
    fn items(&self) -> &Items {
        self.items.get().unwrap()
    }

    fn note(&self, text: String) {
        self.log.borrow_mut().push(text);
    }

    fn show(&self, names: &[&str]) {
        let item = |name: &&str| Item {
            key: name.to_string(),
            name: name.to_uppercase(),
            mark: "•".into(),
            info: "pet".into(),
        };
        self.items().set(names.iter().map(item).collect());
    }

    fn ask(&self, key: &str, select: bool) {
        let this = self.this.clone();
        let entry = Row::entry(&format!("{key}/name"), "Name", "", false, move |text| {
            let menu = this.upgrade().unwrap();
            menu.note(format!("named {text}"));
            menu.items().close();
        });
        let details = vec![Detail::question("Which name?"), entry.into()];
        self.items().ask(key, details, select);
    }
}

impl Owner for Pets {
    fn details(&self, key: &str) -> Vec<Detail> {
        let mut details = vec![Detail::note("About it")];
        for &offer in &*self.offers.borrow() {
            let (this, item) = (self.this.clone(), key.to_owned());
            let row = Row::action(&format!("{key}/{offer}"), offer, None, None, move || {
                let menu = this.upgrade().unwrap();
                menu.note(format!("{offer} {item}"));
                if offer == "Rename" {
                    menu.ask(&item, true);
                }
            });
            details.push(row.into());
        }
        details
    }

    fn opens(&self, key: &str) -> bool {
        key != "new"
    }

    fn cancelled(&self) {
        self.note("cancelled".into());
        self.items().close();
    }
}

impl Menu for Pets {
    const NAME: &'static str = "pets";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        let menu = Rc::new_cyclic(|this: &Weak<Self>| Self {
            this: this.clone(),
            context: context.clone(),
            items: OnceCell::new(),
            offers: RefCell::new(vec!["Feed", "Rename"]),
            log: RefCell::default(),
        });
        MENU.with(|cell| cell.set(menu.clone()).ok().unwrap());
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let this: Weak<Self> = Rc::downgrade(self);
        let items = Items::new(card, &self.context, Self::NAME, "Pets", 200.0, this);
        self.items.set(items).ok().unwrap();
    }

    fn rows(&self) -> Vec<Row> {
        self.items().rows()
    }

    fn opened(&self) {
        self.items().reset();
        self.show(&["cat", "dog", "new"]);
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        self.items().key(key)
    }
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn items() {
    let desk = Desk::new();
    desk.add::<Pets>();
    let menu = MENU.with(|cell| cell.get().unwrap().clone());
    let log = || menu.log.take();
    desk.open("pets");
    assert_eq!(desk.selected(), "• CAT pet");

    // Right or Enter opens one, and Left or Enter closes it.
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "Feed");
    assert!(desk.shows("About it"));
    desk.tap(Key::Left);
    assert_eq!(desk.selected(), "Feed", "it isn't the item's own row");
    desk.tap(Key::Up);
    desk.tap(Key::Left);
    assert!(!desk.shows("Feed"));
    desk.enter();
    desk.enter();
    assert_eq!(log(), ["Feed cat"]);
    desk.go_to("DOG");
    desk.enter();
    assert!(!desk.shows("About it") || menu.items().opened() == Some("dog".into()));
    desk.go_to("DOG");
    desk.enter();
    assert!(!desk.shows("Feed"));
    assert_eq!(desk.selected(), "• DOG pet");

    // Its owner may do something else instead.
    desk.go_to("NEW");
    desk.enter();
    assert_eq!(menu.items().opened(), None);

    // Items keep their places. One that is gone gets dim and closes.
    desk.go_to("CAT");
    desk.enter();
    desk.go_to("Rename");
    menu.show(&["bee", "new", "cat"]);
    assert_eq!(desk.selected(), "Rename");
    menu.offers.replace(vec!["Rename"]);
    menu.show(&["bee", "new", "cat"]);
    assert_eq!(desk.selected(), "Rename");
    assert!(!desk.shows("Feed"));
    let names = |desk: &Desk| {
        let mut texts = desk.texts();
        texts.retain(|text| ["CAT", "DOG", "NEW", "BEE"].contains(&text.as_str()));
        texts
    };
    assert_eq!(names(&desk), ["CAT", "DOG", "NEW", "BEE"]);
    menu.show(&["bee"]);
    assert_eq!(menu.items().opened(), None);
    assert_eq!(desk.selected(), "• CAT pet");
    desk.enter();
    assert_eq!(menu.items().opened(), None, "it is gone");
    menu.show(&["bee", "cat"]);

    // A question stays when the items change, and takes letters.
    desk.enter();
    desk.enter();
    assert!(desk.shows("Which name?") && menu.items().is_asking());
    menu.show(&["bee"]);
    assert!(desk.shows("Which name?"));
    desk.fill_in("Tom");
    desk.enter();
    assert_eq!(log(), ["Rename cat", "named Tom"]);
    assert!(!desk.shows("Which name?") && !menu.items().is_asking());
    assert_eq!(desk.selected(), "• CAT pet");

    // Esc drops a question first. One that comes by itself leaves the selection.
    desk.go_to("BEE");
    menu.ask("dog", false);
    assert_eq!(desk.selected(), "• BEE pet");
    desk.tap(Key::Escape);
    assert_eq!(log(), ["cancelled"]);
    assert!(desk.host.current().is_some());

    // An entry gets the keys only while it is selected, and keeps its text.
    menu.ask("dog", true);
    let entry = || {
        let is_entry = |widget: &gtk::Widget| widget.is::<gtk::Entry>();
        let entry = find(&desk.card().unwrap(), &is_entry).unwrap();
        entry.downcast::<gtk::Entry>().unwrap()
    };
    entry().set_text("To");
    desk.tap(Key::Up);
    assert!(!desk.tap(Key::x), "it isn't for the entry");
    desk.tap(Key::Down);
    let focus = entry().root().and_then(|window| window.focus());
    assert!(focus.is_some_and(|focus| focus.is_ancestor(&entry())));
    assert_eq!(entry().text(), "To");
    assert_eq!(entry().selection_bounds(), None, "typing would replace it");
    desk.tap(Key::Escape);
    assert_eq!(log(), ["cancelled"]);

    // Closing the item, or opening another, is an answer as well.
    for key in [Key::Return, Key::Left] {
        menu.ask("dog", true);
        desk.go_to("DOG");
        desk.tap(key);
        assert_eq!(log(), ["cancelled"], "{key:?}");
        assert!(!desk.shows("Which name?"));
        assert_eq!(menu.items().opened(), None);
        assert_eq!(desk.selected(), "• DOG pet");
    }
    menu.ask("dog", false);
    desk.go_to("BEE");
    desk.enter();
    assert_eq!(log(), ["cancelled"]);
    assert_eq!(menu.items().opened().as_deref(), Some("bee"));
    desk.go_to("BEE");
    desk.enter();
    assert_eq!(log(), Vec::<String>::new());

    // The last details scroll into view.
    menu.show(&["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"]);
    desk.go_to("K");
    desk.enter();
    desk.wait("scrolling", || !menu.items().is_at_top());

    // What happens after closing is a notification.
    menu.items().report("Fed");
    assert!(desk.shows("Fed"));
    desk.tap(Key::Escape);
    assert_eq!(desk.host.current(), None);
    menu.items().report("Fed again");
    assert_eq!(desk.notes(), ["Pets: Fed again"]);
    desk.open("pets");
    assert_eq!(names(&desk), ["CAT", "DOG", "NEW"]);
    assert_eq!(desk.selected(), "• CAT pet");

    // Menus fit the screen that they open on, which can be another each time.
    let width = || desk.card().unwrap().width_request();
    assert_eq!(width(), 504); // for its text size
    let screen = |name: &str, width: u32, focused: bool| {
        json!({"name": name, "focused": focused, "x": 0, "y": 0, "width": width,
            "height": 800, "scale": 2.0, "transform": 0})
    };
    let monitors = json!([screen("A", 2560, false), screen("B", 800, true)]);
    desk.compositor.answer("monitors", &monitors);
    desk.tap(Key::Escape);
    desk.open("pets");
    assert!((380..400).contains(&width()), "{}", width());

    // Hyprland is only asked once each, as drawing waits for it.
    desk.tap(Key::Escape);
    desk.compositor.queries();
    desk.open("pets");
    desk.idle(std::time::Duration::from_millis(150));
    let mut asked = desk.compositor.queries();
    asked.sort();
    assert_eq!(asked, ["layers", "monitors"]);
}
