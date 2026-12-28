use std::time::Duration;

use deskd_audio::SoundMenu;
use deskd_testing::{Desk, find};
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::{self as gtk, prelude::*};
use serde_json::{Value, json};

fn volume(percent: u32) -> Value {
    json!({"mono": {"value_percent": format!("{percent}%")}})
}

fn listing(volumes: [u32; 2], streams: &[(u32, &str)]) -> String {
    let device = |name: &str, label: &str, percent| json!({"name": name, "description": label, "mute": false, "volume": volume(percent)});
    let streams = streams.iter().map(|(index, name)| {
        json!({"index": index, "mute": false, "volume": volume(if *index == 9 { 150 } else { 50 }),
               "properties": {"application.name": name}})
    });
    json!({
        "sinks": [device("spk", "Speaker", volumes[0]), device("hp", "Headphones", volumes[1])],
        "sources": [device("mic", "Microphone of the webcam", 70)],
        "sink_inputs": streams.collect::<Vec<_>>(),
        "source_outputs": [],
    })
    .to_string()
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn sound() {
    let desk = Desk::new();
    let (home, info) = (desk.path(""), desk.path("info"));
    let info_text = |output: &str| {
        json!({"default_sink_name": output, "default_source_name": "mic"}).to_string()
    };
    desk.write("list", listing([40, 80], &[(7, "Firefox"), (8, "mpv")]));
    desk.write("info", info_text("spk"));
    desk.write("events", "");
    // Only the changes are logged.
    desk.program("pactl", "");
    let script = format!(
        "#!/bin/sh\ncase $1 in\n-f) cat '{home}'/$3;;\n\
         subscribe) exec tail -n0 -s0.02 -f '{home}/events';;\n\
         *) echo \"$*\" >>'{home}/log'; sleep 0.1;;\nesac\n",
        home = home.display()
    );
    desk.write("bin/pactl", script);
    let changes = |count: usize| {
        let lines = || desk.read("log").lines().count();
        desk.wait("pactl to run", || lines() >= count);
        desk.idle(Duration::from_millis(150));
        desk.log()
    };
    let event = |text: &str| {
        let old = desk.read("events");
        std::fs::write(desk.path("events"), old + text + "\n").unwrap();
    };

    desk.add::<SoundMenu>();
    desk.open("audio");
    desk.wait("the devices", || desk.shows("Speaker") && desk.shows("mpv"));
    desk.tap(Key::Up);
    desk.tap(Key::Down);
    assert_eq!(desk.selected(), "Speaker \u{f028} 40%");
    // The microphone is the only one, so there is no list of them.
    let texts = desk.texts();
    let times = |text: &str| texts.iter().filter(|shown| *shown == text).count();
    assert_eq!(
        (times("Speaker"), times("Microphone of the webcam")),
        (2, 1)
    );

    // Quick steps: the first runs, and of the others only the last.
    for _ in 0..5 {
        desk.tap(Key::Right);
    }
    assert_eq!(desk.selected(), "Speaker \u{f028} 65%");
    assert_eq!(
        changes(2),
        ["set-sink-volume spk 45%", "set-sink-volume spk 65%"]
    );
    desk.tap(Key::m);
    assert_eq!(changes(1), ["set-sink-mute spk 1"]);
    assert_eq!(desk.selected(), "Speaker \u{f026} 65%");
    desk.enter();
    assert_eq!(changes(1), ["set-sink-mute spk 0"]);

    // What pactl says doesn't count right after a change, but it does later.
    event("Event 'change' on sink #1");
    assert_eq!(desk.selected(), "Speaker \u{f028} 65%");
    desk.wait("the real volume", || {
        desk.selected() == "Speaker \u{f028} 40%"
    });

    // The slider of a program that keeps its place while others come and go.
    let scale = |name: &str| {
        let row = find(&desk.card().unwrap(), &|widget| {
            let is_row = widget.has_css_class("mn-row");
            let label = |widget: &gtk::Widget| {
                let label = widget.downcast_ref::<gtk::Label>();
                label.is_some_and(|label| label.text() == name)
            };
            is_row && find(widget, &label).is_some()
        });
        find(&row.unwrap(), &|widget| widget.is::<gtk::Scale>()).unwrap()
    };
    let slider = scale("mpv");
    desk.write("list", listing([40, 80], &[(9, "Audacity"), (8, "mpv")]));
    event("Event 'new' on sink-input #9");
    desk.wait("the new program", || desk.shows("Audacity"));
    assert!(!desk.shows("Firefox"));
    assert_eq!(scale("mpv"), slider);
    slider.emit_by_name::<bool>("change-value", &[&gtk::ScrollType::Jump, &12.4]);
    assert_eq!(changes(1), ["set-sink-input-volume 8 12%"]);

    // One that is louder than 100% gets quieter in steps too, but not louder.
    desk.go_to("150%");
    desk.tap(Key::Right);
    assert_eq!(changes(1), ["set-sink-input-volume 9 150%"]);
    desk.tap(Key::Left);
    assert_eq!(changes(1), ["set-sink-input-volume 9 145%"]);

    // Another output takes along what plays.
    desk.go_to("Headphones");
    desk.enter();
    assert_eq!(
        changes(3),
        [
            "set-default-sink hp",
            "move-sink-input 9 hp",
            "move-sink-input 8 hp"
        ]
    );
    std::fs::write(&info, info_text("hp")).unwrap();
    event("Event 'change' on server");
    desk.wait("the check mark", || desk.selected() == "✓ Headphones");
    desk.tap(Key::Up);
    assert_eq!(desk.selected(), "Headphones \u{f028} 80%");

    desk.write("list", listing([40, 80], &[]));
    event("Event 'remove' on sink-input #8");
    desk.wait("the note", || desk.shows("Nothing playing"));

    // The last values stay if the sound server is gone.
    desk.write("list", "");
    desk.open("audio");
    desk.idle(Duration::from_millis(100));
    assert!(desk.shows("Headphones"));
    desk.check_sizes();
    desk.go_to("← Back");
}
