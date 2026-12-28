//! How a display should be, and how Hyprland and monitors.lua get told.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

const HEADER: &str = "# Written by deskd from display.toml. Changes here are lost.\n";

/// By description ("desc:Dell U27"), or by port if two displays share theirs.
pub type Rules = BTreeMap<String, Rule>;

/// The defaults match the rule for all displays in hyprland.lua.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub mode: Mode,
    pub position: Position,
    pub scale: Scale,
    pub rotation: Rotation,
    pub vrr: Vrr,
    /// The port of the display that this one shows a copy of.
    pub mirror: String,
}

/// "2560x1440@59.95", or "preferred".
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Mode(String);

impl Default for Mode {
    fn default() -> Self {
        Self("preferred".into())
    }
}

impl TryFrom<String> for Mode {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let is_number = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
        let is_mode = |text: &str| {
            let (size, rate) = text.split_once('@')?;
            let (width, height) = size.split_once('x')?;
            let (whole, part) = rate.split_once('.').unwrap_or((rate, "0"));
            Some([width, height, whole, part].into_iter().all(is_number))
        };
        if text == "preferred" || is_mode(&text) == Some(true) {
            Ok(Self(text))
        } else {
            Err(format!(
                "\"{text}\" is not \"preferred\" or a mode like \"2560x1440@59.95\""
            ))
        }
    }
}

impl From<Mode> for String {
    fn from(mode: Mode) -> Self {
        mode.0
    }
}

impl Mode {
    pub fn new(size: &str, rate: &str) -> Self {
        Self(format!("{size}@{rate}"))
    }

    pub fn size(&self) -> &str {
        self.0.split_once('@').map_or(&self.0, |(size, _)| size)
    }

    pub fn rate(&self) -> &str {
        self.0.split_once('@').map_or("", |(_, rate)| rate)
    }

    pub fn is_preferred(&self) -> bool {
        self.0 == "preferred"
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Scale(f64);

impl Default for Scale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl TryFrom<f64> for Scale {
    type Error = String;

    fn try_from(scale: f64) -> Result<Self, String> {
        if (0.1..=10.0).contains(&scale) {
            Ok(Self(scale))
        } else {
            Err(format!("{scale} is not a scale from 0.1 to 10"))
        }
    }
}

impl From<Scale> for f64 {
    fn from(scale: Scale) -> Self {
        scale.0
    }
}

impl fmt::Display for Scale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Hyprland's numbers have an inexact end.
        write!(f, "{}", (self.0 * 1e5).round() / 1e5)
    }
}

/// Fixed values: how they are written, and how they show.
macro_rules! choice {
    ($name:ident, $kind:ty, $($variant:ident = $value:literal, $text:literal;)+) => {
        #[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
        #[serde(try_from = "Written", into = "Written")]
        pub enum $name {
            #[default]
            $($variant),+
        }

        impl $name {
            pub const ALL: &[(Self, &'static str)] = &[$((Self::$variant, $text)),+];

            pub fn value(self) -> $kind {
                match self {
                    $(Self::$variant => $value),+
                }
            }
        }

        impl TryFrom<Written> for $name {
            type Error = String;

            fn try_from(written: Written) -> Result<Self, String> {
                let all = Self::ALL.iter().map(|(this, _)| *this);
                let mut same = all.filter(|this| Written::from(*this) == written);
                same.next().ok_or_else(|| {
                    let all = Self::ALL.iter().map(|(this, _)| Written::from(*this).to_string());
                    format!("{written} is not one of {}", all.collect::<Vec<_>>().join(", "))
                })
            }
        }

        impl From<$name> for Written {
            fn from(value: $name) -> Self {
                value.value().into()
            }
        }
    };
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Written {
    Number(i64),
    Text(String),
}

impl From<i64> for Written {
    fn from(number: i64) -> Self {
        Self::Number(number)
    }
}

impl From<&str> for Written {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl fmt::Display for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => number.fmt(f),
            Self::Text(text) => write!(f, "\"{text}\""),
        }
    }
}

choice!(Position, &'static str,
    Auto = "auto", "Automatic";
    Left = "auto-left", "Left";
    Right = "auto-right", "Right";
    Above = "auto-up", "Above";
    Below = "auto-down", "Below";
);

choice!(Rotation, i64,
    None = 0, "Normal";
    Quarter = 90, "90°";
    Half = 180, "180°";
    ThreeQuarters = 270, "270°";
);

choice!(Vrr, &'static str,
    Off = "off", "Off";
    On = "on", "On";
    Fullscreen = "fullscreen", "Fullscreen only";
);

impl Rotation {
    /// Hyprland counts quarter turns.
    pub fn turns(self) -> i64 {
        self.value() / 90
    }

    /// None for Hyprland's mirrored ones.
    pub fn from_turns(turns: i64) -> Option<Self> {
        Self::try_from(Written::Number(turns * 90)).ok()
    }
}

impl Vrr {
    fn number(self) -> usize {
        Self::ALL
            .iter()
            .position(|(vrr, _)| *vrr == self)
            .unwrap_or(0)
    }
}

/// The Lua that applies a rule to the display with this key.
pub fn lua(key: &str, rule: &Rule, off: bool) -> String {
    // JSON's quoting of control characters differs from Lua's, but nothing else.
    let quote = |text: &str| {
        let text = text.replace(char::is_control, " ");
        serde_json::Value::String(text).to_string()
    };
    format!(
        "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {}, transform = {}, \
         vrr = {}, mirror = {}, disabled = {off} }})",
        quote(key),
        quote(&rule.mode.0),
        quote(rule.position.value()),
        rule.scale,
        rule.rotation.turns(),
        rule.vrr.number(),
        quote(&rule.mirror),
    )
}

/// The file that monitors.lua reads.
pub fn render(rules: &Rules) -> String {
    let lines = rules.iter().map(|(key, rule)| {
        // These would end the field or the line.
        let field = |text: &str| text.replace(char::is_control, " ");
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            field(key),
            rule.mode,
            rule.position.value(),
            rule.scale,
            rule.rotation.turns(),
            rule.vrr.number(),
            field(&rule.mirror),
        )
    });
    HEADER.to_owned() + &lines.collect::<String>()
}

/// Read what `render` or the Python menu wrote, skipping bad lines as monitors.lua does.
pub fn parse_old(text: &str) -> Rules {
    let rule = |line: &str| {
        let fields: Vec<&str> = line.split('\t').collect();
        let [key, mode, position, scale, turns, vrr, mirror] = fields[..] else {
            return None;
        };
        let rule = Rule {
            mode: mode.to_owned().try_into().ok()?,
            position: Written::from(position).try_into().ok()?,
            scale: scale.parse::<f64>().ok()?.try_into().ok()?,
            rotation: Rotation::from_turns(turns.parse().ok()?)?,
            vrr: Vrr::ALL.get(vrr.parse::<usize>().ok()?)?.0,
            mirror: mirror.to_owned(),
        };
        (!key.is_empty()).then(|| (key.to_owned(), rule))
    };
    text.lines().filter_map(rule).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(toml: &str) -> Rule {
        toml::from_str(toml).unwrap()
    }

    #[test]
    fn reads_every_setting() {
        let text = "mode = \"2560x1440@59.95\"\nposition = \"auto-left\"\nscale = 1.25\n\
                    rotation = 90\nvrr = \"fullscreen\"\nmirror = \"eDP-1\"\n";
        let rule = rule(text);
        assert_eq!((rule.mode.size(), rule.mode.rate()), ("2560x1440", "59.95"));
        assert_eq!(rule.position, Position::Left);
        assert_eq!(rule.rotation, Rotation::Quarter);
        assert_eq!(rule.vrr, Vrr::Fullscreen);
        assert_eq!(toml::to_string(&rule).unwrap(), text);
    }

    #[test]
    fn mistakes_name_what_is_possible() {
        for (text, problem) in [
            ("mode = \"huge\"", "is not \"preferred\" or a mode"),
            ("mode = \"1x@60\"", "is not \"preferred\" or a mode"),
            ("rotation = 45", "45 is not one of 0, 90, 180, 270"),
            (
                "vrr = \"of\"",
                "\"of\" is not one of \"off\", \"on\", \"fullscreen\"",
            ),
            ("scale = 0.0", "is not a scale"),
        ] {
            let error = toml::from_str::<Rule>(text).unwrap_err().to_string();
            assert!(error.contains(problem), "{error}");
        }
    }

    #[test]
    fn the_copy_for_hyprland_can_be_read_again() {
        let dell = "mode = \"2560x1440@59.95\"\nposition = \"auto-left\"\nscale = 1.25\n\
                    rotation = 90\nvrr = \"fullscreen\"\nmirror = \"eDP-1\"";
        let rules = Rules::from([
            ("desc:Dell U27".into(), rule(dell)),
            ("DP-1".into(), Rule::default()),
        ]);
        let text = render(&rules);
        assert!(text.contains("desc:Dell U27\t2560x1440@59.95\tauto-left\t1.25\t1\t2\teDP-1\n"));
        assert!(text.contains("DP-1\tpreferred\tauto\t1\t0\t0\t\n"));
        assert_eq!(parse_old(&text), rules);
    }

    #[test]
    fn skips_bad_lines() {
        let bad = "# note\nnonsense\n\tpreferred\tauto\t1\t0\t0\t\nDP-1\thuge\tauto\t1\t0\t0\t\n\
                   DP-1\tpreferred\tnowhere\t1\t0\t0\t\nDP-1\tpreferred\tauto\t0\t0\t0\t\n\
                   DP-1\tpreferred\tauto\t1\t9\t0\t\nDP-1\tpreferred\tauto\t1\t0\tx\t\n";
        let good = "DP-2\tpreferred\tauto\t1\t0\t0\t\n";
        let rules = parse_old(&(bad.to_owned() + good));
        assert_eq!(rules, Rules::from([("DP-2".into(), Rule::default())]));
    }

    #[test]
    fn lua_quotes_names_and_clears_the_mirror() {
        let text = lua("desc:A \"B\"\n", &Rule::default(), false);
        assert!(text.contains(r#"output = "desc:A \"B\" ""#), "{text}");
        assert!(text.contains(r#"mirror = """#) && text.contains("disabled = false"));
    }
}
