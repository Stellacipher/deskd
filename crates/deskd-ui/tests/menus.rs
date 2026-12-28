//! Drives a sample menu in a real window. Run by scripts/test-headless.sh.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deskd_core::paths::Paths;
use deskd_ui::edge::Along;
use deskd_ui::list::{Height, List};
use deskd_ui::menu::{Card, Context, Menu, Status};
use deskd_ui::rows::{NumberSpec, Row};
use deskd_ui::{Host, gdk, gtk4 as gtk};
use gtk::glib;
use gtk::prelude::*;

struct Sample {
    log: Rc<RefCell<Vec<String>>>,
    switch: Row,
    number: Row,
    reset: Row,
    back: Row,
    status: RefCell<Option<Status>>,
}

thread_local! {
    static MENU: RefCell<Option<Rc<Sample>>> = const { RefCell::new(None) };
}

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
struct Nothing {}

impl Menu for Sample {
    const NAME: &'static str = "sample";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 460;
    type Config = Nothing;

    fn new(_context: &Context, _config: Nothing) -> Rc<Self> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let note = |name: &'static str| {
            let log = log.clone();
            move |value: String| log.borrow_mut().push(format!("{name} {value}"))
        };
        let (switched, numbered, reset) = (note("switch"), note("number"), note("reset"));
        let spec = NumberSpec {
            lowest: 0.1,
            highest: 10.0,
            step: |value, by| value + f64::from(by),
            parse: |text| {
                text.parse()
                    .ok()
                    .filter(|value| (0.1..=10.0).contains(value))
            },
            show: |value| format!("{value:?}"),
        };
        let menu = Rc::new(Self {
            switch: Row::toggle("switch", "A switch", move |on| switched(on.to_string())),
            number: Row::number("number", "A number", spec, move |value| {
                numbered(value.to_string())
            }),
            reset: Row::action(
                "reset",
                "Reset all of the settings in this menu to their defaults, however long that is",
                Some('r'),
                Some("Really?"),
                move || reset("done".into()),
            ),
            back: Row::back(),
            status: RefCell::default(),
            log,
        });
        MENU.set(Some(menu.clone()));
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.title("Sample");
        card.add(&self.switch);
        card.add(&self.number);
        self.status.replace(Some(card.status()));
        card.add(&self.reset);
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        vec![
            self.switch.clone(),
            self.number.clone(),
            self.reset.clone(),
            self.back.clone(),
        ]
    }

    fn opened(&self) {
        self.log.borrow_mut().clear();
        self.switch.set_on(false);
        self.number.set_number(1.0);
    }
}

/// A long list that can be searched, with rows of the other kinds.
struct Finder {
    list: RefCell<Option<List>>,
    status: RefCell<Option<Status>>,
    choice: Row,
    entry: Row,
    back: Row,
    log: Rc<RefCell<Vec<String>>>,
    context: Context,
}

thread_local! {
    static FINDER: RefCell<Option<Rc<Finder>>> = const { RefCell::new(None) };
}

impl Menu for Finder {
    const NAME: &'static str = "finder";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    const CSS: &'static str = ".finder-mark { color: #405060; }";
    type Config = Nothing;

    fn new(context: &Context, _config: Nothing) -> Rc<Self> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (chosen, typed) = (log.clone(), log.clone());
        let menu = Rc::new(Self {
            list: RefCell::default(),
            status: RefCell::default(),
            choice: Row::choice("choice", "A choice", None, move |value| {
                chosen.borrow_mut().push(format!("choice {value}"))
            }),
            entry: Row::entry("entry", "A text", "", false, move |text| {
                typed.borrow_mut().push(format!("typed {text}"))
            }),
            back: Row::back(),
            log,
            context: context.clone(),
        });
        FINDER.set(Some(menu.clone()));
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.search();
        let list = card.list(Height::Fixed(120.0));
        for number in 1..=20 {
            let (log, context) = (self.log.clone(), self.context.clone());
            let use_it = move || {
                log.borrow_mut().push(format!("used {number}"));
                if number == 3 {
                    context.go_to("sample");
                }
                if number == 4 {
                    context.go_to("python");
                }
            };
            let words = if number % 2 == 0 { "even" } else { "odd" };
            let (key, text) = (format!("row-{number}"), format!("Row {number}"));
            list.add(&Row::mark(&key, &text, "x", words, None, use_it));
        }
        self.list.replace(Some(list));
        self.status.replace(Some(card.status()));
        card.add(&self.choice);
        card.add(&self.entry);
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = self.list.borrow().as_ref().unwrap().rows();
        rows.extend([&self.choice, &self.entry, &self.back].map(Clone::clone));
        rows
    }

    fn searched(&self, text: &str) {
        self.list.borrow().as_ref().unwrap().search(text);
    }
}

const NONE: gdk::ModifierType = gdk::ModifierType::empty();

/// Let GTK work until something is true, or give up after 3 seconds.
fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "waited too long for {what}"
        );
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Test {
    host: Rc<Host>,
    menu: Rc<Sample>,
    folder: tempfile::TempDir,
    /// What was opened of other programs' menus.
    elsewhere: Rc<RefCell<Vec<String>>>,
}

impl Test {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("waybar")).unwrap();
        let test = |folder: &tempfile::TempDir| Paths {
            config: folder.path().join("deskd"),
            state: folder.path().join("state"),
            user_config: folder.path().to_owned(),
            root: folder.path().to_owned(),
            cache: folder.path().join("cache"),
            home: folder.path().join("home"),
        };
        palette(&folder, "#102030");
        let elsewhere = Rc::new(RefCell::new(Vec::new()));
        let went = elsewhere.clone();
        let context = Context::new(
            test(&folder),
            None,
            |title, text| panic!("unexpected notification: {title}: {text}"),
            move |path| went.borrow_mut().push(path.to_owned()),
        );
        let host = Host::new(context);
        host.add::<Sample>();
        host.add::<Finder>();
        Self {
            host,
            menu: MENU.take().unwrap(),
            folder,
            elsewhere,
        }
    }

    fn open(&self) {
        self.host.close();
        assert!(self.host.open("sample"));
        let card = self.card();
        wait("the menu to open", || {
            card.is_mapped() && card.height() > 100
        });
    }

    fn card(&self) -> gtk::Widget {
        find(&self.host.window("sample").unwrap().upcast(), &|w| {
            w.has_css_class("card")
        })
        .unwrap()
    }

    fn entry(&self) -> gtk::Entry {
        find(&self.card(), &|w| w.is::<gtk::Entry>())
            .unwrap()
            .downcast()
            .unwrap()
    }

    /// Press and let go.
    fn tap(&self, key: gdk::Key) -> bool {
        let used = self.host.key(key, NONE);
        self.host.key_released(key);
        used
    }

    /// Open the other sample from this one, and return it.
    fn finder(&self) -> Rc<Finder> {
        assert!(self.host.open("finder"));
        let menu = FINDER.with_borrow(|menu| menu.clone().unwrap());
        let list = menu.list.borrow().as_ref().unwrap().content().clone();
        wait("the list", || list.is_mapped() && list.height() > 100);
        menu.log.take();
        menu
    }

    fn context_select(&self, key: &str) {
        let menu = FINDER.with_borrow(|menu| menu.clone().unwrap());
        menu.context.select(key);
        assert_eq!(selected_in(&menu), key);
    }

    fn type_text(&self, text: &str) {
        for letter in text.chars() {
            assert!(self.tap(gdk::Key::from_name(letter.to_string()).unwrap_or(gdk::Key::space)));
        }
    }

    fn log(&self) -> Vec<String> {
        self.menu.log.take()
    }

    fn selected(&self) -> String {
        self.menu
            .rows()
            .iter()
            .find(|row| row.is_selected())
            .unwrap()
            .key()
            .to_owned()
    }

    fn status(&self) -> String {
        self.menu.status.borrow().as_ref().unwrap().text()
    }
}

fn palette(folder: &tempfile::TempDir, surface: &str) {
    let mut css = format!("@define-color surface {surface};\n");
    for name in ["base", "text", "subtext", "overlay", "blue", "red"] {
        css += &format!("@define-color {name} #f8f8f2;\n");
    }
    fs::write(folder.path().join("waybar/colors.css"), css).unwrap();
}

fn walk(widget: &gtk::Widget, visit: &mut dyn FnMut(&gtk::Widget)) {
    visit(widget);
    let mut child = widget.first_child();
    while let Some(widget) = child {
        walk(&widget, visit);
        child = widget.next_sibling();
    }
}

fn find(widget: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    let mut found = None;
    walk(widget, &mut |widget| {
        if found.is_none() && wanted(widget) {
            found = Some(widget.clone());
        }
    });
    found
}

/// The color near the left edge of a widget, as drawn: [red, green, blue].
fn pixel(widget: &gtk::Widget) -> [u8; 3] {
    let (width, height) = (widget.width(), widget.height());
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, width.into(), height.into());
    let renderer = widget.native().unwrap().renderer().unwrap();
    let texture = renderer.render_texture(snapshot.to_node().unwrap(), None);
    let mut data = vec![0; (texture.width() * texture.height() * 4) as usize];
    texture.download(&mut data, (texture.width() * 4) as usize);
    let at = ((texture.height() / 2 * texture.width() + 6) * 4) as usize;
    [data[at + 2], data[at + 1], data[at]] // stored blue first
}

fn down_and_up_wrap_around(test: &Test) {
    assert_eq!(test.selected(), "switch");
    test.tap(gdk::Key::Up);
    assert_eq!(test.selected(), "back");
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Down);
    assert_eq!(test.selected(), "number");
}

fn enter_toggles_a_switch_once_while_held(test: &Test) {
    test.host.key(gdk::Key::Return, NONE);
    test.host.key(gdk::Key::Return, NONE);
    assert_eq!(test.log(), ["switch true"]);
    test.host.key_released(gdk::Key::Return);
    test.tap(gdk::Key::Return);
    assert_eq!(test.log(), ["switch false"]);
}

fn left_and_right_step_a_number_while_held(test: &Test) {
    test.tap(gdk::Key::Down);
    for _ in 0..3 {
        test.host.key(gdk::Key::Right, NONE);
    }
    test.tap(gdk::Key::Left);
    assert_eq!(test.log(), ["number 2", "number 3", "number 4", "number 3"]);
}

fn typing_a_number(test: &Test) {
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Return);
    assert!(test.entry().get_visible());
    assert_eq!(test.entry().text(), "1.0");
    assert!(!test.tap(gdk::Key::_2), "the entry should get digits");
    assert!(!test.tap(gdk::Key::r), "the entry should get letters");
    assert!(!test.tap(gdk::Key::Left), "the entry should get arrows");
    test.entry().set_text("2.5");
    test.tap(gdk::Key::Return);
    assert_eq!(test.log(), ["number 2.5"]);
    assert!(!test.entry().get_visible());
}

fn typing_nonsense_says_the_range(test: &Test) {
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Return);
    test.entry().set_text("11");
    test.tap(gdk::Key::Return);
    assert_eq!(test.status(), "Enter a number from 0.1 to 10");
    assert!(test.log().is_empty());
    assert!(test.entry().get_visible());
}

fn escape_cancels_typing_then_closes(test: &Test) {
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Return);
    test.entry().set_text("5");
    test.tap(gdk::Key::Escape);
    assert!(!test.entry().get_visible());
    assert_eq!(test.host.current(), Some("sample"));
    test.tap(gdk::Key::Escape);
    assert_eq!(test.host.current(), None);
    assert!(!test.host.window("sample").unwrap().is_visible());
    assert!(test.log().is_empty());
}

fn moving_away_cancels_typing(test: &Test) {
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Return);
    test.tap(gdk::Key::Down);
    assert!(!test.entry().get_visible());
}

fn confirmation_needs_y_or_a_second_enter(test: &Test) {
    // The letter asks, and never confirms.
    test.tap(gdk::Key::r);
    test.tap(gdk::Key::r);
    test.tap(gdk::Key::R);
    assert_eq!(test.selected(), "reset");
    assert!(test.log().is_empty());
    test.tap(gdk::Key::y);
    assert_eq!(test.log(), ["reset done"]);
    // N and moving away take it back.
    test.tap(gdk::Key::r);
    test.tap(gdk::Key::n);
    test.tap(gdk::Key::y);
    test.tap(gdk::Key::r);
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Up);
    test.tap(gdk::Key::Return);
    assert!(test.log().is_empty());
    test.tap(gdk::Key::Return);
    assert_eq!(test.log(), ["reset done"]);
    // Shortcuts of other programs are left alone.
    assert!(!test.host.key(gdk::Key::r, gdk::ModifierType::CONTROL_MASK));
}

fn disabled_rows_ignore_their_letter(test: &Test) {
    test.menu.reset.set_enabled(false);
    test.tap(gdk::Key::r);
    test.tap(gdk::Key::y);
    test.menu.reset.set_enabled(true);
    assert!(test.log().is_empty());
}

fn toggling_opens_and_closes_one_window(test: &Test) {
    let windows = gtk::Window::list_toplevels().len();
    assert!(test.host.toggle("sample"));
    assert_eq!(test.host.current(), None);
    assert!(test.host.toggle("sample"));
    assert_eq!(test.host.current(), Some("sample"));
    assert!(test.host.open("sample"));
    assert_eq!(gtk::Window::list_toplevels().len(), windows);
    assert!(!test.host.open("nope"));
    assert_eq!(test.host.current(), Some("sample"));
}

fn back_goes_home(test: &Test) {
    test.tap(gdk::Key::Up);
    test.tap(gdk::Key::Return);
    assert_eq!(test.elsewhere.take(), ["control"]);
    assert_eq!(test.host.current(), None);
}

fn selected_in(menu: &Finder) -> String {
    let rows = menu.rows();
    let row = rows.iter().find(|row| row.is_selected());
    row.unwrap().key().to_owned()
}

fn typing_searches(test: &Test) {
    let menu = test.finder();
    let keys = || -> Vec<String> { menu.rows().iter().map(|row| row.key().to_owned()).collect() };
    assert_eq!(menu.rows().len(), 23);
    test.type_text("even 1");
    assert_eq!(selected_in(&menu), "row-10");
    assert_eq!(
        keys()[..5],
        ["row-10", "row-12", "row-14", "row-16", "row-18"]
    );
    test.tap(gdk::Key::BackSpace);
    test.tap(gdk::Key::BackSpace);
    assert_eq!(keys().len(), 13);
    // Esc clears the search first, and other shortcuts aren't text.
    assert!(!test.host.key(gdk::Key::x, gdk::ModifierType::CONTROL_MASK));
    test.tap(gdk::Key::Escape);
    assert_eq!((keys().len(), test.host.current()), (23, Some("finder")));
    test.type_text("q");
    assert_eq!(keys(), ["choice", "entry", "back"]);
    test.host.close();
    test.finder();
    assert_eq!(keys().len(), 23, "a new start");
    test.tap(gdk::Key::Escape);
    assert_eq!(test.host.current(), None);
}

fn lists_scroll_to_the_selected_row(test: &Test) {
    let menu = test.finder();
    let list = menu.list.borrow().clone().unwrap();
    let scroller = list.content().ancestor(gtk::ScrolledWindow::static_type());
    let scroller = scroller.and_downcast::<gtk::ScrolledWindow>().unwrap();
    wait("the height", || scroller.height() == 144); // 120 for 18px text
    let shown = |key: &str| {
        let rows = menu.rows();
        let row = rows.iter().find(|row| row.key() == key).unwrap();
        let place = row.widget().compute_bounds(&scroller).unwrap();
        place.y() >= 0.0 && place.y() + place.height() <= 144.5
    };
    assert!(shown("row-1") && !shown("row-20"));
    for _ in 0..4 {
        test.tap(gdk::Key::Up);
    }
    assert_eq!(selected_in(&menu), "row-20");
    wait("the last row", || shown("row-20"));
    assert!(!shown("row-1"));
}

fn choices_go_around(test: &Test) {
    let menu = test.finder();
    let options = ["a", "b", "c"].map(|value| (value.to_owned(), value.to_uppercase()));
    menu.choice.set_options(options.to_vec(), "b");
    test.context_select("choice");
    for key in [
        gdk::Key::Left,
        gdk::Key::Left,
        gdk::Key::Right,
        gdk::Key::Return,
    ] {
        test.tap(key);
    }
    assert_eq!(
        menu.log.take(),
        ["choice a", "choice c", "choice a", "choice b"]
    );
    menu.choice.set_options(options[..1].to_vec(), "a");
    test.tap(gdk::Key::Right);
    assert!(menu.log.take().is_empty());
    menu.choice.set_options(options.to_vec(), "gone");
    test.tap(gdk::Key::Left);
    assert_eq!(menu.log.take(), ["choice a"]);
}

fn entries_take_every_letter(test: &Test) {
    let menu = test.finder();
    test.context_select("entry");
    menu.context.focus_selected();
    assert!(!test.tap(gdk::Key::e), "the entry gets it, not the search");
    assert!(!test.tap(gdk::Key::Left));
    let entry = find(menu.entry.widget().upcast_ref(), &|w| w.is::<gtk::Entry>());
    entry
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap()
        .set_text("some text");
    test.tap(gdk::Key::Return);
    assert_eq!(menu.log.take(), ["typed some text"]);
    test.tap(gdk::Key::Down);
    menu.context.focus_selected();
    test.type_text("o");
    assert_eq!(selected_in(&menu), "row-1");
}

fn links_and_back(test: &Test) {
    let menu = test.finder();
    test.context_select("row-3");
    test.tap(gdk::Key::Return);
    assert_eq!(test.host.current(), Some("sample"));
    test.tap(gdk::Key::Up);
    test.tap(gdk::Key::Return);
    // The menu that led there opens again. "sample" is none of its rows.
    assert_eq!(
        (test.host.current(), selected_in(&menu)),
        (Some("finder"), "row-1".into())
    );
    test.context_select("row-4");
    test.tap(gdk::Key::Return);
    assert_eq!(test.host.current(), None);
    assert_eq!(test.elsewhere.take(), ["finder/python"]);
    // Another program says where Back leads.
    assert!(test.host.open("control/finder/sample"));
    for wanted in [Some("finder"), None] {
        test.tap(gdk::Key::Up);
        test.tap(gdk::Key::Return);
        assert_eq!(test.host.current(), wanted);
    }
    assert_eq!(test.elsewhere.take(), ["control"]);
}

/// Send a click to a widget's own click handler, at a place inside the widget.
fn click(widget: &impl IsA<gtk::Widget>, signal: &str, presses: i32, x: f64, y: f64) {
    let controllers = widget.observe_controllers();
    let gesture = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i).and_downcast::<gtk::GestureClick>())
        .next()
        .unwrap();
    gesture.emit_by_name::<()>(signal, &[&presses, &x, &y]);
}

fn only_a_click_beside_the_card_closes(test: &Test) {
    let window = test.host.window("sample").unwrap();
    let card = test.card().compute_bounds(&window).unwrap();
    let (x, y) = (f64::from(card.x()), f64::from(card.y()));
    click(&window, "pressed", 1, x + 5.0, y + 5.0);
    assert_eq!(test.host.current(), Some("sample"));
    click(&window, "pressed", 1, x - 5.0, y + 5.0);
    assert_eq!(test.host.current(), None);
}

fn a_double_click_does_not_confirm(test: &Test) {
    let label = find(&test.card(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|label| label.text().starts_with("Reset all"))
    });
    let row = label.unwrap().parent().unwrap();
    click(&row, "released", 1, 1.0, 1.0);
    click(&row, "released", 2, 1.0, 1.0);
    assert_eq!(test.selected(), "reset");
    assert!(test.log().is_empty());
    click(&row, "released", 1, 1.0, 1.0);
    assert_eq!(test.log(), ["reset done"]);
}

fn colors_come_from_the_palette(test: &Test) {
    let selected = || find(&test.card(), &|w| w.has_css_class("selected")).unwrap();
    assert_eq!(pixel(&selected()), [0x10, 0x20, 0x30]);
    palette(&test.folder, "#a0b0c0");
    test.open();
    assert_eq!(pixel(&selected()), [0xa0, 0xb0, 0xc0]);
    palette(&test.folder, "#102030");
}

fn card_fits_at_every_text_size(test: &Test) {
    for size in 12..=22 {
        test.host
            .set_look(toml::from_str(&format!("[text]\nsize = {size}\n")).unwrap());
        let wanted = (460.0 * f64::from(size) / 15.0).round() as i32;
        test.open();
        let card = test.card();
        // With padding and border, which width() leaves out.
        let outer = || card.compute_bounds(&card).unwrap().width().round() as i32;
        wait(&format!("{wanted}px at size {size}"), || outer() == wanted);
        walk(&card, &mut |widget| {
            if widget.is::<gtk::Label>() && widget.is_mapped() {
                let bounds = widget.compute_bounds(&card).unwrap();
                assert!(
                    bounds.x() + bounds.width() <= card.width() as f32,
                    "too wide at {size}"
                );
            }
        });
    }
    test.host.set_look(Default::default());
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn menus() {
    gtk::init().unwrap();
    let test = Test::new();
    // GTK works on one thread only, so these take turns.
    macro_rules! run {
        ($($case:ident),* $(,)?) => {$(
            eprintln!("  {}", stringify!($case));
            test.open();
            $case(&test);
        )*};
    }
    run!(
        down_and_up_wrap_around,
        enter_toggles_a_switch_once_while_held,
        left_and_right_step_a_number_while_held,
        typing_a_number,
        typing_nonsense_says_the_range,
        escape_cancels_typing_then_closes,
        moving_away_cancels_typing,
        confirmation_needs_y_or_a_second_enter,
        disabled_rows_ignore_their_letter,
        toggling_opens_and_closes_one_window,
        back_goes_home,
        only_a_click_beside_the_card_closes,
        a_double_click_does_not_confirm,
        colors_come_from_the_palette,
        card_fits_at_every_text_size,
        typing_searches,
        lists_scroll_to_the_selected_row,
        choices_go_around,
        entries_take_every_letter,
        links_and_back,
    );
}
