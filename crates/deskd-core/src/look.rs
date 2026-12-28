//! How menus look, from look.toml. The stylesheet is written for 15px text, and
//! everything here resizes from that.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use crate::config::{self, ConfigError};
use crate::edge::Edge;
use crate::paths::Paths;

const BASE_SIZE: f64 = 15.0;

/// A whole number within limits.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(try_from = "i64")]
pub struct Within<const LOWEST: i64, const HIGHEST: i64>(i64);

impl<const LOWEST: i64, const HIGHEST: i64> Within<LOWEST, HIGHEST> {
    pub const LOWEST: i64 = LOWEST;
    pub const HIGHEST: i64 = HIGHEST;

    pub fn get(self) -> i64 {
        self.0
    }
}

impl<const LOWEST: i64, const HIGHEST: i64> TryFrom<i64> for Within<LOWEST, HIGHEST> {
    type Error = String;

    fn try_from(value: i64) -> Result<Self, String> {
        if (LOWEST..=HIGHEST).contains(&value) {
            Ok(Self(value))
        } else {
            Err(format!(
                "{value} is not a whole number from {LOWEST} to {HIGHEST}"
            ))
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    /// One of the names in themes.toml. Without it, the theme stays as it is.
    pub theme: Option<String>,
    pub text: Text,
    pub menus: Menus,
    /// The images of each theme that has its own.
    pub wallpapers: BTreeMap<String, Wallpapers>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Wallpapers {
    pub desktop: Option<PathBuf>,
    pub lockscreen: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Text {
    pub size: Within<12, 22>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Menus {
    pub edge: Edge,
    pub row_spacing: Within<2, 16>,
    pub corners: Within<0, 30>,
    pub opacity: Within<50, 100>,
    pub animation: Animation,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Animation {
    Off,
    Fast,
    Normal,
    Slow,
}

impl Animation {
    pub const ALL: [Self; 4] = [Self::Off, Self::Fast, Self::Normal, Self::Slow];

    pub fn milliseconds(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Fast => 120,
            Self::Normal => 220,
            Self::Slow => 400,
        }
    }

    /// As written in look.toml.
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Slow => "slow",
        }
    }
}

impl Default for Text {
    fn default() -> Self {
        Self { size: Within(18) }
    }
}

impl Default for Menus {
    fn default() -> Self {
        Self {
            edge: Edge::Top,
            row_spacing: Within(7),
            corners: Within(12),
            opacity: Within(95),
            animation: Animation::Normal,
        }
    }
}

impl Look {
    pub fn file(paths: &Paths) -> PathBuf {
        paths.config.join("look.toml")
    }

    pub fn load(paths: &Paths) -> Result<Self, ConfigError> {
        config::load(&Self::file(paths))
    }

    /// Resize a length made for 15px text.
    pub fn px(&self, size: f64) -> i32 {
        (size * self.text.size.0 as f64 / BASE_SIZE).round() as i32
    }

    /// Resize every length in a stylesheet, except thin lines.
    pub fn scale(&self, css: &str) -> String {
        let mut parts = css.split("px").peekable();
        let mut scaled = String::new();
        while let Some(part) = parts.next() {
            let digits = part
                .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
                .len();
            let (before, number) = part.split_at(digits);
            scaled += before;
            match number.parse::<f64>() {
                Ok(size) if size > 2.0 && parts.peek().is_some() => {
                    scaled += &self.px(size).to_string();
                }
                _ => scaled += number,
            }
            if parts.peek().is_some() {
                scaled += "px";
            }
        }
        scaled
    }

    /// The styles that hold the other settings, for the stylesheet to use.
    pub fn variables(&self) -> String {
        format!(
            "@define-color menuBg alpha(@base, {});\nwindow {{ --corner: {}px; --row-pad: {}px; }}\n",
            self.menus.opacity.0 as f64 / 100.0,
            self.menus.corners.0,
            self.px(self.menus.row_spacing.0 as f64),
        )
    }

    /// How long a menu takes to slide open, in milliseconds.
    pub fn slide_ms(&self) -> u32 {
        self.menus.animation.milliseconds()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::config::{ConfigError, load};

    use super::*;

    fn read(text: &str) -> Result<Look, ConfigError> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("look.toml");
        fs::write(&path, text).unwrap();
        load(&path)
    }

    #[test]
    fn reads_every_setting() {
        let look = read(
            "[text]\nsize = 12\n[menus]\nedge = \"top\"\nrow_spacing = 2\ncorners = 0\n\
             opacity = 50\nanimation = \"slow\"\n",
        )
        .unwrap();
        assert_eq!(
            (look.text.size.0, look.menus.opacity.0, look.slide_ms()),
            (12, 50, 400)
        );
        assert_eq!(Look::default().slide_ms(), 220);
    }

    #[test]
    fn out_of_range_names_the_line() {
        let error = read("[text]\nsize = 40\n").unwrap_err();
        assert_eq!(error.line, Some(2));
        assert!(error.message.contains("12 to 22"), "{error}");
    }

    #[test]
    fn other_edges_say_not_yet() {
        for edge in ["bottom", "left", "right", "center"] {
            let error = read(&format!("[menus]\nedge = \"{edge}\"\n")).unwrap_err();
            assert_eq!(error.line, Some(2));
            assert!(
                error.message.contains("only \"top\" works for now"),
                "{error}"
            );
        }
        let error = read("[menus]\nedge = \"tpo\"\n").unwrap_err();
        assert!(!error.message.contains("for now"), "{error}");
    }

    #[test]
    fn scale_resizes_all_but_thin_lines() {
        let look = Look::default();
        assert_eq!(
            look.scale("a{margin:10px 2px -12px;font-size:15px} /* px */"),
            "a{margin:12px 2px -14px;font-size:18px} /* px */"
        );
        assert_eq!(look.px(460.0), 552);
    }

    #[test]
    fn variables_match_python() {
        assert_eq!(
            Look::default().variables(),
            "@define-color menuBg alpha(@base, 0.95);\nwindow { --corner: 12px; --row-pad: 8px; }\n"
        );
    }
}
