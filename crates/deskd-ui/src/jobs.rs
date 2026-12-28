//! Slow work, away from the thread that draws.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::{gio, glib};

/// Do something on another thread, then use what it returned here.
pub fn background<R: Send + 'static>(
    work: impl FnOnce() -> R + Send + 'static,
    done: impl FnOnce(R) + 'static,
) {
    glib::spawn_future_local(async move {
        // Fails only if the work panicked, which is in the journal then.
        if let Ok(result) = gio::spawn_blocking(work).await {
            done(result);
        }
    });
}

/// Something that will happen, unless this is dropped before.
pub struct Timer(glib::JoinHandle<()>);

impl Drop for Timer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[must_use = "it stops when dropped"]
pub fn after(time: Duration, done: impl FnOnce() + 'static) -> Timer {
    Timer(glib::spawn_future_local(async move {
        glib::timeout_future(time).await;
        done();
    }))
}

/// Do something again and again, for the first time after `time`.
#[must_use = "it stops when dropped"]
pub fn every(time: Duration, work: impl Fn() + 'static) -> Timer {
    Timer(glib::spawn_future_local(async move {
        loop {
            glib::timeout_future(time).await;
            work();
        }
    }))
}

type Work<T, R> = fn(T) -> R;

/// Does one thing at a time. Of those asked for meanwhile, only the newest is done.
pub struct Newest<T: 'static, R: 'static> {
    work: Work<T, R>,
    done: Box<dyn Fn(R)>,
    running: Cell<bool>,
    next: RefCell<Option<T>>,
}

impl<T: Send, R: Send> Newest<T, R> {
    /// `done` gets the result of each.
    pub fn new(work: Work<T, R>, done: impl Fn(R) + 'static) -> Rc<Self> {
        Rc::new(Self {
            work,
            done: Box::new(done),
            running: Cell::new(false),
            next: RefCell::new(None),
        })
    }

    pub fn start(self: &Rc<Self>, input: T) {
        self.next.replace(Some(input));
        if !self.running.get() {
            self.run_next();
        }
    }

    fn run_next(self: &Rc<Self>) {
        let Some(input) = self.next.take() else {
            return;
        };
        self.running.set(true);
        let (work, jobs): (_, Weak<Self>) = (self.work, Rc::downgrade(self));
        background(
            move || work(input),
            move |result| {
                if let Some(jobs) = jobs.upgrade() {
                    jobs.running.set(false);
                    (jobs.done)(result);
                    if !jobs.running.get() {
                        jobs.run_next();
                    }
                }
            },
        );
    }
}
