//! Changes to the TOML files while deskd runs. Run by scripts/test-headless.sh.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deskd_core::paths::Paths;
use deskd_ui::edge::Along;
use deskd_ui::menu::{Card, Context, Menu};
use deskd_ui::rows::Row;
use deskd_ui::{Host, glib, gtk4, reload};
use gtk4::prelude::*;

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    n: i64,
}

struct Sample(Row);

thread_local! {
    static CHANGES: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
}

impl Menu for Sample {
    const NAME: &'static str = "sample";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 300;
    type Config = Config;

    fn new(_context: &Context, _config: Config) -> Rc<Self> {
        Rc::new(Self(Row::back()))
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.0);
    }

    fn rows(&self) -> Vec<Row> {
        vec![self.0.clone()]
    }

    fn config_changed(&self, config: Config) {
        CHANGES.with_borrow_mut(|changes| changes.push(config.n));
    }
}

fn run_for(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn reloading() {
    gtk4::init().unwrap();
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir_all(folder.path().join("waybar")).unwrap();
    let colors: String = [
        "base", "surface", "text", "subtext", "overlay", "blue", "red",
    ]
    .map(|name| format!("@define-color {name} #888888;\n"))
    .concat();
    fs::write(folder.path().join("waybar/colors.css"), colors).unwrap();
    let paths = Paths {
        config: folder.path().join("deskd"),
        state: folder.path().join("state"),
        user_config: folder.path().to_owned(),
        root: folder.path().to_owned(),
        cache: folder.path().join("cache"),
        home: folder.path().join("home"),
    };
    let notes = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = notes.clone();
    let context = Context::new(
        paths,
        None,
        move |_, text| log.borrow_mut().push(text.to_owned()),
        |_| {},
    );
    let host = Host::new(context);
    host.add::<Sample>();
    let _watch = reload::watch(&host).unwrap();
    let file = folder.path().join("deskd/sample.toml");
    let changes = || CHANGES.take();

    // Saving applies at once, though the folder didn't exist before.
    fs::write(&file, "n = 1\n").unwrap();
    run_for(400);
    assert_eq!(changes(), [1]);

    // Saving without a change does nothing.
    fs::write(&file, "n = 1 # same\n").unwrap();
    run_for(400);
    assert!(changes().is_empty());

    // Editors write another file and move it into place.
    fs::write(folder.path().join("deskd/.new"), "n = 2\n").unwrap();
    fs::rename(folder.path().join("deskd/.new"), &file).unwrap();
    run_for(400);
    assert_eq!(changes(), [2]);

    // A half-written file isn't reported.
    fs::write(&file, "n = \n").unwrap();
    run_for(20);
    fs::write(&file, "n = 3\n").unwrap();
    run_for(400);
    assert_eq!(changes(), [3]);
    assert!(notes.take().is_empty());

    // A mistake keeps the last good settings, and is reported once.
    fs::write(&file, "\nn = \"x\"\n").unwrap();
    run_for(400);
    fs::write(folder.path().join("deskd/look.toml"), "[text]\nsize = 14\n").unwrap();
    run_for(400);
    assert!(changes().is_empty());
    let reported = notes.take();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0].starts_with("sample.toml, line 2: "),
        "{reported:?}"
    );

    // The look applied meanwhile.
    let card = host
        .window("sample")
        .unwrap()
        .child()
        .unwrap()
        .first_child()
        .unwrap();
    assert_eq!(card.width_request(), 280);

    // Correcting it applies, and the same mistake is news again.
    fs::write(&file, "n = 4\n").unwrap();
    run_for(400);
    assert_eq!(changes(), [4]);
    fs::write(&file, "\nn = \"x\"\n").unwrap();
    run_for(400);
    assert_eq!(notes.take().len(), 1);

    // Without the file, defaults return.
    fs::remove_file(&file).unwrap();
    run_for(400);
    assert_eq!(changes(), [0]);
}
