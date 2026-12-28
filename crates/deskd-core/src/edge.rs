//! Where on the screen menus sit. Only `deskd-ui` uses it.

use serde::Deserialize;

/// The screen edge that menus hang from.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub enum Edge {
    #[default]
    Top,
}

/// Where along the edge a menu sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Along {
    Start,
    Center,
    End,
}

impl TryFrom<String> for Edge {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        match name.as_str() {
            "top" => Ok(Self::Top),
            "bottom" | "left" | "right" | "center" => {
                Err(format!("only \"top\" works for now, not \"{name}\""))
            }
            _ => Err(format!("\"{name}\" is not a screen edge; use \"top\"")),
        }
    }
}

impl Edge {
    /// The card's class for this edge in style.css.
    pub fn css_class(self) -> &'static str {
        match self {
            Self::Top => "edge-top",
        }
    }
}
