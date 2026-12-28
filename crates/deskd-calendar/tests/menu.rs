use deskd_calendar::CalendarMenu;
use deskd_testing::{Desk, find};
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::{self as gtk, prelude::*};
use jiff::{ToSpan, ZonedDateTime};

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn calendar() {
    let desk = Desk::new();
    desk.write(".local/state/deskd/calendar-open", "");
    desk.add::<CalendarMenu>();
    let is_marked = || desk.path(".local/state/deskd/calendar-open").exists();
    assert!(!is_marked(), "left behind by a crash");
    desk.open("calendar");
    assert!(is_marked());

    let today = ZonedDateTime::now().date();
    let title = |months: i32| {
        let month = today.first_of_month().saturating_add(months.months());
        month.strftime("%B %Y").to_string()
    };
    assert!(desk.shows(&title(0)));
    let marked = find(&desk.card().unwrap(), &|widget| {
        widget.has_css_class("today")
    });
    let marked = marked.unwrap().downcast::<gtk::Label>().unwrap();
    assert_eq!(marked.text(), today.day().to_string());

    let press = |text: &str| {
        let button = find(&desk.card().unwrap(), &|widget| {
            let button = widget.downcast_ref::<gtk::Button>();
            button.is_some_and(|button| button.label().is_some_and(|label| label == text))
        });
        button.unwrap().emit_by_name::<()>("clicked", &[]);
    };
    press("›");
    assert!(desk.shows(&title(1)));
    for _ in 0..14 {
        press("‹");
    }
    assert!(desk.shows(&title(-13)));

    // Keys that mean nothing here do nothing, and it starts with this month again.
    desk.enter();
    desk.tap(Key::Down);
    desk.tap(Key::Escape);
    assert_eq!(desk.host.current(), None);
    assert!(!is_marked());
    desk.open("calendar");
    assert!(desk.shows(&title(0)));
    desk.check_sizes();
}
