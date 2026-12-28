//! The stylesheet: the theme's colors, the look, then style.css.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;

use gtk4::{CssProvider, gdk};

use crate::look::Look;

const SHEET: &str = include_str!("style.css");

pub struct Style {
    provider: CssProvider,
    /// The current theme's colors, shared with Waybar.
    palette: PathBuf,
    /// The menus' own styles.
    extra: RefCell<String>,
    loaded: RefCell<Option<(String, Look)>>,
}

impl Style {
    pub fn new(palette: PathBuf) -> Self {
        let provider = CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            // Above gtk-4.0/gtk.css, which GTK loads only once. It defines the same
            // color names, so its old colors would win after a theme change.
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
            );
        }
        Self {
            provider,
            palette,
            extra: RefCell::default(),
            loaded: RefCell::default(),
        }
    }

    /// Add a menu's styles. They work after the next refresh.
    pub fn add(&self, css: &str) {
        if !css.is_empty() {
            self.extra.borrow_mut().push_str(css);
            self.loaded.replace(None);
        }
    }

    /// Load the styles again if the theme or the look changed.
    pub fn refresh(&self, look: &Look) {
        let palette = match fs::read_to_string(&self.palette) {
            Ok(palette) => palette,
            Err(error) => {
                eprintln!(
                    "theme colors not loaded: {}: {error}",
                    self.palette.display()
                );
                return;
            }
        };
        let wanted = Some((palette, look.clone()));
        if *self.loaded.borrow() != wanted {
            let (palette, look) = wanted.as_ref().expect("set above");
            let sheets = look.scale(&(SHEET.to_owned() + &self.extra.borrow()));
            let css = [palette.as_str(), &look.variables(), &sheets].join("\n");
            self.provider.load_from_string(&css);
            self.loaded.replace(wanted);
        }
    }
}
