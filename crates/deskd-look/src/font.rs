//! The font size of GTK apps, which goes with the text size of the menus.

use anyhow::{Context, Result};
use deskd_core::command::{output, run};

const FONT: [&str; 2] = ["org.gnome.desktop.interface", "font-name"];

/// Give apps the font size, in points, that goes with a text size.
pub fn apply(text_size: i64) -> Result<()> {
    let font = output(&["gsettings", "get", FONT[0], FONT[1]])?;
    let font = font.trim().trim_matches('\'');
    let new = resized(font, text_size).with_context(|| format!("no size in the font {font:?}"))?;
    if new == font {
        return Ok(());
    }
    run(&["gsettings", "set", FONT[0], FONT[1], &new])
}

/// "Roboto Mono 10" with the size that goes with the menus' text size.
fn resized(font: &str, text_size: i64) -> Option<String> {
    let (name, size) = font.rsplit_once(' ')?;
    size.parse::<f64>().ok()?;
    // 10 points go with 15 pixels.
    let points = (text_size as f64 * 10.0 / 15.0).round();
    (!name.trim().is_empty()).then(|| format!("{} {points}", name.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_keep_their_font() {
        assert_eq!(resized("Roboto Mono 10", 18).unwrap(), "Roboto Mono 12");
        assert_eq!(resized("Roboto Mono 10.5", 15).unwrap(), "Roboto Mono 10");
        for broken in ["", "Roboto", "10", " 10"] {
            assert_eq!(resized(broken, 18), None, "{broken:?}");
        }
    }
}
