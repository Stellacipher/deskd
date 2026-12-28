//! Runs pactl.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use deskd_core::command::run;
use deskd_ui::jobs::background;

/// Runs one command at a time, in order. A volume that still waits is replaced by a newer
/// one for the same row, so dragging a slider doesn't leave a queue behind.
#[derive(Default)]
pub struct Runner {
    waiting: RefCell<VecDeque<(Option<String>, Vec<String>)>>,
    running: Cell<bool>,
}

impl Runner {
    /// `replaces` names what only the newest command counts for.
    pub fn run(self: &Rc<Self>, command: Vec<String>, replaces: Option<&str>) {
        let mut waiting = self.waiting.borrow_mut();
        let mut commands = waiting.iter_mut();
        match commands.find(|(key, _)| key.is_some() && key.as_deref() == replaces) {
            Some((_, old)) => *old = command,
            None => waiting.push_back((replaces.map(str::to_owned), command)),
        }
        drop(waiting);
        if !self.running.get() {
            self.run_next();
        }
    }

    fn run_next(self: &Rc<Self>) {
        let next = self.waiting.borrow_mut().pop_front();
        self.running.set(next.is_some());
        let Some((_, command)) = next else { return };
        let this = self.clone();
        background(
            move || {
                let mut words = vec!["timeout", "3", "pactl"];
                words.extend(command.iter().map(String::as_str));
                // The menu shows what really is after the next reading.
                let _ = run(&words);
            },
            move |()| this.run_next(),
        );
    }
}
