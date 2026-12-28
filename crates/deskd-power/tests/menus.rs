use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use deskd_power::{PowerMenu, UsageMenu};
use deskd_testing::Desk;
use deskd_testing::bus::Bus;
use deskd_ui::gdk::Key;
use deskd_ui::glib::prelude::*;
use jiff::{ToSpan, ZonedDateTime};

const PROFILES: &str = "net.hadess.PowerProfiles";

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn power() {
    let bus = Bus::new();
    let desk = Desk::new();
    let hibernate = Rc::new(RefCell::new("na"));
    let can = hibernate.clone();
    bus.own("org.freedesktop.login1");
    let _login = bus.object(
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
        "<method name='CanHibernate'><arg type='s' direction='out'/></method>",
        move |_, _| Ok(Some((*can.borrow(),).to_variant())),
    );
    let (flag, log) = (
        desk.path("recording"),
        ".local/state/battery-log/2099-01.jsonl",
    );
    let flag_text = flag.display();
    desk.program(
        "systemctl",
        &format!(
            "case \"$*\" in\n*is-enabled*) [ -e '{flag_text}' ] ;;\n\
             *disable*) rm '{flag_text}' ;;\n*) [ ! -e '{flag_text}.broken' ] && touch '{flag_text}' ;;\nesac"
        ),
    );
    let battery = |status: &str, percent: &str| {
        let folder = "root/sys/class/power_supply/BAT0";
        desk.write(&format!("{folder}/status"), status);
        desk.write(&format!("{folder}/capacity"), percent);
    };
    battery("Discharging", "50");
    let now = ZonedDateTime::now().datetime();
    let entry = |days: i64, name: &str| {
        let time = now
            .saturating_sub(days.days())
            .strftime("%Y-%m-%dT%H:%M:%S");
        format!(
            "{{\"ts\": \"{time}\", \"watts\": 60, \"cpu_busy\": 100, \
             \"apps\": [{{\"name\": \"{name}\", \"cpu\": 50, \"procs\": 1}}]}}\n"
        )
    };
    let entries: String = ('a'..='l')
        .map(|n| entry(3, &format!("tool-{n}")))
        .collect();
    // One older than a week.
    desk.add::<PowerMenu>();
    desk.add::<UsageMenu>();

    // Nothing is recorded until someone switches it on.
    desk.open("power");
    desk.wait("the state", || desk.shows("Recording is off"));
    assert!(!flag.exists());
    desk.open("usage");
    desk.wait("the state", || desk.shows("Recording is off"));
    desk.go_to("Record battery usage");
    desk.log();
    desk.write("recording.broken", "");
    desk.enter();
    desk.wait("the problem", || !desk.notes().is_empty());
    assert!(!flag.exists());
    std::fs::remove_file(desk.path("recording.broken")).unwrap();
    desk.wait("the state", || !desk.is_on());
    desk.enter();
    desk.wait("the switch", || desk.shows("Not used on battery"));
    assert!(desk.is_on());
    assert!(flag.exists());
    let calls = desk.log().join("\n");
    let wanted = "systemctl --user enable --now battery-log.timer";
    assert!(calls.contains(wanted), "{calls}");
    desk.enter();
    desk.wait("the switch", || desk.shows("Recording is off"));
    assert!(!desk.is_on() && !flag.exists());
    let calls = desk.log().join("\n");
    let wanted = "systemctl --user disable --now battery-log.timer";
    assert!(calls.contains(wanted), "{calls}");
    desk.host.close();

    // What was recorded before still shows.
    desk.write(log, entry(20, "old") + &entries);

    // Without the service, its rows can't be selected.
    desk.open("power");
    assert!(
        desk.shows("50%  Discharging")
            && desk.shows("Profiles need tuned-ppd or power-profiles-daemon")
    );
    desk.wait("the log", || desk.shows("tool-f"));
    assert!(!desk.shows("tool-g") && !desk.shows("old"));
    assert!(desk.shows("0.2 h on battery, 60.0 W on average") && desk.shows("0.5 Wh"));
    assert_eq!(desk.selected(), "Lock L");
    desk.wait("login's answer", || !desk.shows("Hibernate"));
    battery("Discharging", "49");
    desk.wait("the change", || desk.shows("49%  Discharging"));

    // The service starts while the menu is open.
    let profiles = bus.object(
        "/net/hadess/PowerProfiles",
        PROFILES,
        "<property name='ActiveProfile' type='s' access='readwrite'/>",
        |_, _| Ok(None),
    );
    profiles.set("ActiveProfile", "balanced");
    bus.own(PROFILES);
    desk.wait("the service", || desk.shows("✓"));
    assert!(!desk.shows("Profiles need"));
    *hibernate.borrow_mut() = "yes";
    desk.open("power");
    assert_eq!(desk.selected(), "✓ Balanced B");
    desk.wait("login's answer", || desk.shows("Hibernate"));
    desk.tap(Key::f);
    desk.wait("the switch", || desk.shows("Using Performance"));
    assert_eq!(
        profiles.get("ActiveProfile").unwrap().str(),
        Some("performance")
    );
    desk.wait("the check mark", || desk.selected() == "✓ Performance F");
    // Changed by something else.
    profiles.set("ActiveProfile", "power-saver");
    desk.wait("the check mark", || desk.selected() == "Performance F");

    // The session. What can't be undone asks first.
    desk.compositor.commands();
    desk.tap(Key::r);
    assert!(desk.selected().starts_with("Restart? "));
    desk.tap(Key::n);
    desk.tap(Key::d);
    desk.tap(Key::d);
    assert!(desk.selected().starts_with("Shut down? "));
    assert_eq!(desk.compositor.commands(), Vec::<String>::new());
    desk.tap(Key::y);
    assert_eq!(desk.host.current(), None);
    let command = "/dispatch hl.dsp.exec_cmd(\"'systemctl' 'poweroff'\")";
    assert_eq!(desk.compositor.commands(), [command]);

    // All programs, for the same period.
    desk.open("power");
    desk.check_sizes();
    desk.go_to("Period");
    assert_eq!(desk.selected(), "Period Last 7 days ‹ ›");
    desk.tap(Key::Right);
    desk.wait("the older entry", || {
        desk.selected() == "Period Last 30 days ‹ ›"
    });
    desk.tap(Key::u);
    assert_eq!(desk.host.current(), Some("usage"));
    assert_eq!(desk.selected(), "Period Last 30 days ‹ ›");
    desk.wait("the log", || desk.shows("tool-l") && desk.shows("old"));
    desk.tap(Key::Down);
    assert!(
        desk.selected().ends_with("0.5 Wh 4% 50% 1m"),
        "{}",
        desk.selected()
    );
    desk.check_sizes();
    desk.tap(Key::Left);
    desk.tap(Key::Left);
    desk.wait("the last day", || desk.shows("Recording is off"));
    desk.idle(Duration::from_millis(50));
    desk.host.close();
    desk.open("power");
    desk.tap(Key::u);
    desk.go_to("← Back");
    desk.enter();
    assert_eq!(desk.host.current(), Some("power"));
    assert_eq!(desk.selected(), "All programs U");
}
