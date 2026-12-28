use deskd_system::CpuMenu;

mod common;
use common::{desk, rows};

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn cpu() {
    let desk = desk();
    desk.write("root/sys/class/hwmon/hwmon3/name", "k10temp\n");
    desk.write("root/sys/class/hwmon/hwmon3/temp1_input", "61500\n");
    desk.add::<CpuMenu>();

    // Its total and temperature come with the second reading.
    desk.open("cpu");
    assert!(desk.shows("…"));
    desk.wait("the CPU's use", || {
        desk.shows("61°C   ") && desk.shows("0.0%")
    });
    desk.check_sizes();

    // The next opening starts without a search.
    desk.open("cpu");
    desk.wait("the processes", || rows(&desk) > 1);
    desk.type_text("nosuchthing");
    assert!(desk.shows("Nothing found"));
    desk.check_sizes();
    desk.open("cpu");
    assert!(desk.shows("Type to search"));
    desk.wait("the processes", || rows(&desk) > 1);
}
