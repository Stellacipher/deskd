//! The window behind a menu, and where it sits on the screen.
//!
//! It is transparent and covers the screen below the bar, so that a click beside
//! the visible card closes the menu while the bar stays clickable.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene};
use gtk4_layer_shell::{Edge as Side, KeyboardMode, Layer, LayerShell};

use crate::edge::{Along, Edge};
use crate::look::Look;

/// Tells deskd's menus from others in Hyprland's events.
pub const NAMESPACE: &str = "deskd";
/// The gap to the screen's side for menus at the end of the bar.
const SIDE_GAP: i32 = 8;

pub struct MenuWindow {
    pub window: gtk4::Window,
    pub content: gtk4::Box,
    reveal: gtk4::Revealer,
    width: i32,
}

impl MenuWindow {
    pub fn new(edge: Edge, along: Along, width: i32) -> Self {
        let window = gtk4::Window::builder().decorated(false).build();
        if gtk4_layer_shell::is_supported() {
            window.init_layer_shell();
            window.set_namespace(Some(NAMESPACE));
            window.set_layer(Layer::Overlay);
            for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
                window.set_anchor(side, true);
            }
            window.set_exclusive_zone(-1); // cover the whole screen, then leave a margin
        } else {
            window.set_default_size(1280, 771); // in tests
        }

        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content.add_css_class("card");
        content.add_css_class(edge.css_class());

        // Slides, so the card seems to come out of the bar.
        let reveal = gtk4::Revealer::builder().child(&content).build();
        let along = match along {
            Along::Start => gtk4::Align::Start,
            Along::Center => gtk4::Align::Center,
            Along::End => gtk4::Align::End,
        };
        match edge {
            Edge::Top => {
                reveal.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
                reveal.set_valign(gtk4::Align::Start);
                reveal.set_halign(along);
                if along != gtk4::Align::Center {
                    reveal.set_margin_start(SIDE_GAP);
                    reveal.set_margin_end(SIDE_GAP);
                }
            }
        }
        window.set_child(Some(&reveal));
        Self {
            window,
            content,
            reveal,
            width,
        }
    }

    /// Fit the parts sized in code to the look.
    pub fn resize(&self, look: &Look) {
        let screen = gdk::Display::default()
            .and_then(|display| display.monitors().item(0).and_downcast::<gdk::Monitor>())
            .map_or(i32::MAX, |monitor| monitor.geometry().width());
        let width = look.px(self.width.into()).min(screen - 2 * SIDE_GAP);
        self.content.set_size_request(width, -1);
        self.reveal.set_transition_duration(look.slide_ms());
    }

    /// Create the surface without showing anything, so that the first opening is quick.
    pub fn prepare(&self) {
        self.window
            .set_keyboard_mode_if_supported(KeyboardMode::None);
        self.window.present();
        self.window.set_visible(false);
    }

    pub fn show(&self, bar_height: i32) {
        if self.window.is_layer_window() {
            self.window.set_margin(Side::Top, bar_height);
        }
        self.window
            .set_keyboard_mode_if_supported(KeyboardMode::Exclusive);
        self.reveal.set_reveal_child(false);
        self.window.present();
        // Once it is on screen, so that the slide shows.
        let (frames, reveal) = (Rc::new(Cell::new(0)), self.reveal.clone());
        self.window.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            if frames.get() < 3 {
                return glib::ControlFlow::Continue;
            }
            reveal.set_reveal_child(true);
            glib::ControlFlow::Break
        });
    }

    pub fn hide(&self) {
        self.window
            .set_keyboard_mode_if_supported(KeyboardMode::None);
        self.window.set_visible(false);
    }

    /// Whether a point of the window is on the card.
    pub fn is_on_card(&self, x: f64, y: f64) -> bool {
        self.content
            .compute_bounds(&self.window)
            .is_some_and(|card| card.contains_point(&graphene::Point::new(x as f32, y as f32)))
    }
}

trait KeyboardIfSupported {
    fn set_keyboard_mode_if_supported(&self, mode: KeyboardMode);
}

impl KeyboardIfSupported for gtk4::Window {
    fn set_keyboard_mode_if_supported(&self, mode: KeyboardMode) {
        if self.is_layer_window() {
            self.set_keyboard_mode(mode);
        }
    }
}
