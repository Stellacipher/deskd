//! The keybinds and changes to them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use deskd_core::text::has_words;
use serde::Deserialize;

const HEADER: &str = "# Written by deskd from keybinds.toml. Changes here are lost.\n";
/// Modifiers in the order that combos have them, with Hyprland's bits.
pub const MODIFIERS: [(&str, u64); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];
/// The section of the user's own commands.
pub const CUSTOM: &str = "custom";

/// What MOD stands for in keys.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub enum Mod {
    #[default]
    #[serde(rename = "SUPER")]
    Super,
    #[serde(rename = "ALT")]
    Alt,
    #[serde(rename = "CTRL + ALT")]
    CtrlAlt,
}

impl Mod {
    pub const ALL: [Self; 3] = [Self::Alt, Self::CtrlAlt, Self::Super];

    pub fn keys(self) -> &'static str {
        match self {
            Self::Super => "SUPER",
            Self::Alt => "ALT",
            Self::CtrlAlt => "CTRL + ALT",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Super => "Super",
            Self::Alt => "Alt",
            Self::CtrlAlt => "Ctrl + Alt",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.keys() == text)
    }
}

/// Keys that a bind can have, such as `MOD + SHIFT + G`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub struct Keys(String);

impl TryFrom<String> for Keys {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let mut parts: Vec<&str> = text.split(" + ").collect();
        let key = parts.pop().unwrap_or_default();
        if parts.first() != Some(&"MOD") || key.is_empty() || key.contains(char::is_whitespace) {
            return Err(format!("{text:?} is not like \"MOD + SHIFT + G\""));
        }
        let is_modifier = |part: &&&str| MODIFIERS.iter().any(|(name, _)| *name == **part);
        match parts[1..].iter().find(|part| !is_modifier(part)) {
            Some(part) => Err(format!("{part:?} is not SUPER, CTRL, ALT or SHIFT")),
            None => Ok(Self(text)),
        }
    }
}

impl Deref for Keys {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// A text that isn't empty and stays on one line, as in the file that Hyprland gets.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub struct Line(String);

impl TryFrom<String> for Line {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        if text.trim().is_empty() || text.contains(char::is_control) {
            return Err("This needs a text without tabs and line breaks".into());
        }
        Ok(Self(text))
    }
}

impl Deref for Line {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// The number of a command that the user added.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(try_from = "String")]
pub struct Number(pub u32);

impl TryFrom<String> for Number {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let number = text.parse().ok().filter(|_| !text.starts_with('+'));
        let number = number.ok_or(format!("{text:?} is not a number"))?;
        Ok(Self(number))
    }
}

impl Number {
    pub fn id(self) -> String {
        format!("{CUSTOM}.{}", self.0)
    }

    pub fn of(id: &str) -> Option<Self> {
        let number = id.strip_prefix(CUSTOM)?.strip_prefix('.')?;
        Self::try_from(number.to_owned()).ok()
    }
}

/// A command that the user added.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub keys: Keys,
    pub name: Line,
    pub command: Line,
}

/// What was changed. `keybinds.toml` holds the same.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    #[serde(rename = "mod")]
    pub mod_key: Mod,
    /// The binds that are off.
    pub off: BTreeSet<String>,
    /// Other keys for binds.
    pub keys: BTreeMap<String, Keys>,
    pub custom: BTreeMap<Number, Custom>,
}

/// One that `hyprland.lua` declares, or that the user added.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Bind {
    pub id: String,
    pub name: String,
    pub default: String,
    pub submap: String,
    pub readonly: bool,
    /// It opens a menu, so losing it by accident would be bad.
    pub protected: bool,
    #[serde(skip)]
    pub keys: String,
    #[serde(skip)]
    pub off: bool,
}

impl Bind {
    pub fn group(&self) -> &str {
        self.id.split('.').next().unwrap_or_default()
    }

    /// What Hyprland compares, so binds with equal slots are in conflict.
    pub fn slot(&self, mod_key: Mod) -> Slot {
        let keys = resolve(&self.keys, mod_key);
        let mut parts: Vec<&str> = keys.split(" + ").collect();
        let key = parts.pop().unwrap_or_default().to_lowercase();
        let held = MODIFIERS.iter().filter(|(name, _)| parts.contains(name));
        let mask = held.map(|(_, bit)| bit).sum();
        (self.submap.clone(), mask, key)
    }
}

/// The submap, the modifiers' bits and the key.
pub type Slot = (String, u64, String);

fn resolve(keys: &str, mod_key: Mod) -> String {
    match keys.strip_prefix("MOD") {
        Some(rest) => format!("{}{rest}", mod_key.keys()),
        None => keys.to_owned(),
    }
}

/// Read what `render` or the Python menu wrote. Bad lines are skipped, as in keybinds.lua.
pub fn parse(text: &str) -> Changes {
    let mut changes = Changes::default();
    let keys = |text: &str| Keys::try_from(text.to_owned()).ok();
    let line = |text: &str| Line::try_from(text.to_owned()).ok();
    for fields in text
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
    {
        match fields[..] {
            ["mod", text] => changes.mod_key = Mod::parse(text).unwrap_or(changes.mod_key),
            ["keys", id, text] => {
                if let Some(keys) = keys(text) {
                    changes.keys.insert(id.to_owned(), keys);
                }
            }
            ["off", id] => {
                changes.off.insert(id.to_owned());
            }
            ["custom", id, combo, name, command] => {
                let fields = (Number::of(id), keys(combo), line(name), line(command));
                if let (Some(number), Some(keys), Some(name), Some(command)) = fields {
                    let custom = Custom {
                        keys,
                        name,
                        command,
                    };
                    changes.custom.entry(number).or_insert(custom);
                }
            }
            _ => {}
        }
    }
    changes
}

/// The file that keybinds.lua reads.
pub fn render(changes: &Changes) -> String {
    let mut text = HEADER.to_owned();
    if changes.mod_key != Mod::default() {
        text += &format!("mod\t{}\n", changes.mod_key.keys());
    }
    for (id, keys) in &changes.keys {
        text += &format!("keys\t{id}\t{}\n", &**keys);
    }
    for id in &changes.off {
        text += &format!("off\t{id}\n");
    }
    for (number, custom) in &changes.custom {
        let (keys, name, command) = (&*custom.keys, &*custom.name, &*custom.command);
        text += &format!("custom\t{}\t{keys}\t{name}\t{command}\n", number.id());
    }
    text
}

/// Every bind with its keys and state once changes are applied.
pub fn effective(declared: &[Bind], changes: &Changes) -> Vec<Bind> {
    let declared = declared.iter().map(|bind| {
        let changed = changes.keys.get(&bind.id).filter(|_| !bind.readonly);
        Bind {
            keys: changed.map_or(&*bind.default, |keys| keys).to_owned(),
            off: !bind.readonly && changes.off.contains(&bind.id),
            ..bind.clone()
        }
    });
    let custom = changes.custom.iter().map(|(number, custom)| {
        let id = number.id();
        Bind {
            name: custom.name.to_string(),
            default: custom.keys.to_string(),
            keys: changes.keys.get(&id).unwrap_or(&custom.keys).to_string(),
            off: changes.off.contains(&id),
            id,
            ..Bind::default()
        }
    });
    declared.chain(custom).collect()
}

/// The other active binds on the same keys.
pub fn rivals(binds: &[Bind], mod_key: Mod, id: &str) -> Vec<Bind> {
    let Some(wanted) = binds.iter().find(|bind| bind.id == id) else {
        return Vec::new();
    };
    let wanted = wanted.slot(mod_key);
    let others = binds.iter().filter(|bind| bind.id != id && !bind.off);
    others
        .filter(|bind| bind.slot(mod_key) == wanted)
        .cloned()
        .collect()
}

/// The groups of active binds that share keys.
pub fn clashes(binds: &[Bind], mod_key: Mod) -> Vec<Vec<Bind>> {
    let mut slots: Vec<(Slot, Vec<Bind>)> = Vec::new();
    for bind in binds.iter().filter(|bind| !bind.off) {
        let slot = bind.slot(mod_key);
        match slots.iter_mut().find(|(other, _)| *other == slot) {
            Some((_, group)) => group.push(bind.clone()),
            None => slots.push((slot, vec![bind.clone()])),
        }
    }
    let groups = slots.into_iter().map(|(_, group)| group);
    groups.filter(|group| group.len() > 1).collect()
}

/// The keys to store for a key with these modifiers held. None without the mod key.
pub fn combo(mod_key: Mod, held: &[&str], key: &str) -> Option<Keys> {
    let needed: Vec<&str> = mod_key.keys().split(" + ").collect();
    if !needed.iter().all(|name| held.contains(name)) {
        return None;
    }
    let extra = MODIFIERS.iter().map(|(name, _)| *name);
    let extra = extra.filter(|name| held.contains(name) && !needed.contains(name));
    let parts: Vec<&str> = ["MOD"].into_iter().chain(extra).chain([key]).collect();
    Keys::try_from(parts.join(" + ")).ok()
}

pub fn pretty(keys: &str, mod_key: Mod) -> String {
    let keys = resolve(keys, mod_key);
    let names = keys.split(" + ").map(|part| match part {
        "SUPER" => "Super",
        "CTRL" => "Ctrl",
        "ALT" => "Alt",
        "SHIFT" => "Shift",
        "mouse:272" => "Left button",
        "mouse:273" => "Right button",
        key => key.strip_prefix("XF86").unwrap_or(key),
    });
    names.collect::<Vec<_>>().join(" + ")
}

pub fn section_name(group: &str) -> String {
    if group == "resize" {
        return "Resize mode".into();
    }
    let mut letters = group.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// For sorting "Workspace 2" before "Workspace 10": the texts and numbers in it.
fn natural(text: &str) -> Vec<(String, u64)> {
    let mut parts: Vec<(String, u64)> = vec![(String::new(), 0)];
    let mut in_number = false;
    for letter in text.to_lowercase().chars() {
        let digit = letter.to_digit(10);
        if digit.is_none() && in_number {
            parts.push((String::new(), 0));
        }
        in_number = digit.is_some();
        let (text, number) = parts.last_mut().expect("starts with one");
        match digit {
            Some(digit) => *number = number.saturating_mul(10).saturating_add(digit.into()),
            None => text.push(letter),
        }
    }
    parts
}

/// The binds in a group, or in all, that match every searched word.
pub fn listed(binds: &[Bind], mod_key: Mod, group: Option<&str>, search: &str) -> Vec<Bind> {
    let matches = |bind: &&Bind| {
        let section = section_name(bind.group());
        let text = format!("{section} {} {}", bind.name, pretty(&bind.keys, mod_key));
        group.is_none_or(|group| group == bind.group()) && has_words(&text, search)
    };
    let mut found: Vec<Bind> = binds.iter().filter(matches).cloned().collect();
    found.sort_by_cached_key(|bind| (section_name(bind.group()), natural(&bind.name)));
    found
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn bind(id: &str, name: &str, default: &str) -> Bind {
        Bind {
            id: id.into(),
            name: name.into(),
            default: default.into(),
            keys: default.into(),
            ..Bind::default()
        }
    }

    pub fn declared() -> Vec<Bind> {
        vec![
            bind("apps.term", "Terminal", "MOD + Return"),
            Bind {
                protected: true,
                ..bind("apps.menu", "Launcher", "MOD + D")
            },
            bind("apps.files", "Files", "MOD + SHIFT + F"),
            bind("media.mute", "Mute", "XF86AudioMute"),
            Bind {
                readonly: true,
                ..bind("mouse.drag", "Drag", "MOD + mouse:272")
            },
            Bind {
                readonly: true,
                submap: "resize".into(),
                ..bind("resize.h", "Narrower", "h")
            },
        ]
    }

    /// Changes from the lines of the file.
    pub fn changes(lines: &str) -> Changes {
        parse(&lines.replace('|', "\t"))
    }

    #[test]
    fn round_trip() {
        let text = "mod|ALT\nkeys|apps.term|MOD + T\noff|apps.files\n\
                    custom|custom.2|MOD + M|Music|play 'a  b'\n";
        let changes = changes(text);
        assert_eq!(changes.mod_key, Mod::Alt);
        assert_eq!(&*changes.custom[&Number(2)].command, "play 'a  b'");
        assert_eq!(
            render(&changes),
            HEADER.to_owned() + &text.replace('|', "\t")
        );
    }

    #[test]
    fn skips_bad_lines() {
        let found = changes(
            "# note\n\nmod|CTRL\nkeys|a|SHIFT + G\nkeys|a\nkeys|c|MOD + HYPER + G\nnonsense\n\
             custom|custom.1|G|Name|cmd\ncustom|other|MOD + G|Name|cmd\nkeys|b|MOD + J\n",
        );
        assert_eq!(found, changes("keys|b|MOD + J\n"));
    }

    #[test]
    fn reads_toml() {
        let read = |text: &str| toml::from_str::<Changes>(text).map_err(|error| error.to_string());
        let text = "mod = \"CTRL + ALT\"\noff = [\"apps.files\"]\n\
                    [keys]\n\"apps.term\" = \"MOD + T\"\n\
                    [custom.2]\nkeys = \"MOD + M\"\nname = \"Music\"\ncommand = \"play\"\n";
        let same = "mod|CTRL + ALT\nkeys|apps.term|MOD + T\noff|apps.files\n\
                    custom|custom.2|MOD + M|Music|play\n";
        assert_eq!(read(text), Ok(changes(same)));
        for (text, problem) in [
            ("[keys]\nx = \"G\"\n", "is not like"),
            ("[keys]\nx = \"MOD + FOO + G\"\n", "\"FOO\" is not"),
            ("[custom.x]\nkeys = \"MOD + M\"\n", "not a number"),
            (
                "[custom.1]\nkeys = \"MOD + M\"\nname = \"a\\tb\"\ncommand = \"c\"\n",
                "without tabs",
            ),
            ("mod = \"HYPER\"\n", "unknown variant"),
        ] {
            let error = read(text).unwrap_err();
            assert!(error.contains(problem), "{error}");
        }
    }

    #[test]
    fn readonly_ignores_changes() {
        let changes = changes("keys|mouse.drag|MOD + G\noff|mouse.drag\n");
        let binds = effective(&declared(), &changes);
        assert_eq!(binds[4], declared()[4]);
    }

    #[test]
    fn conflicts() {
        let rivals = |keys: &str, change: fn(&mut Bind)| {
            let mut b = bind("b", "B", keys);
            change(&mut b);
            let binds = [bind("a", "A", "MOD + SHIFT + CTRL + g"), b];
            rivals(&binds, Mod::Super, "a").len()
        };
        // Neither the order of modifiers nor the case matters.
        assert_eq!(rivals("MOD + CTRL + SHIFT + G", |_| {}), 1);
        assert_eq!(rivals("MOD + SHIFT + G", |_| {}), 0);
        let same = "MOD + CTRL + SHIFT + G";
        assert_eq!(rivals(same, |bind| bind.submap = "resize".into()), 0);
        assert_eq!(rivals(same, |bind| bind.off = true), 0);
    }

    #[test]
    fn another_mod_key_can_merge_combos() {
        let binds = [bind("a", "A", "MOD + X"), bind("b", "B", "MOD + CTRL + X")];
        assert!(clashes(&binds, Mod::Super).is_empty());
        assert_eq!(clashes(&binds, Mod::CtrlAlt), [binds.to_vec()]);
    }

    #[test]
    fn combos() {
        let combo = |key, held: &[&str]| combo(key, held, "G").map(|keys| keys.to_string());
        assert_eq!(combo(Mod::Super, &["SHIFT"]), None);
        assert_eq!(combo(Mod::CtrlAlt, &["ALT"]), None);
        let keys = combo(Mod::Super, &["SHIFT", "SUPER"]);
        assert_eq!(keys.as_deref(), Some("MOD + SHIFT + G"));
        let keys = combo(Mod::Alt, &["SUPER", "ALT"]);
        assert_eq!(keys.as_deref(), Some("MOD + SUPER + G"));
        assert_eq!(
            pretty("MOD + SHIFT + G", Mod::CtrlAlt),
            "Ctrl + Alt + Shift + G"
        );
        assert_eq!(pretty("MOD + mouse:272", Mod::Super), "Super + Left button");
        assert_eq!(pretty("XF86AudioMute", Mod::Super), "AudioMute");
    }

    #[test]
    fn lists_and_finds() {
        let names = |group: Option<&str>, search: &str| {
            let binds = effective(&declared(), &Changes::default());
            let found = listed(&binds, Mod::Super, group, search);
            found.into_iter().map(|bind| bind.name).collect::<Vec<_>>()
        };
        assert_eq!(names(Some("apps"), ""), ["Files", "Launcher", "Terminal"]);
        assert_eq!(names(None, "").len(), declared().len());
        assert_eq!(names(None, "shift f"), ["Files"]);
        assert_eq!(names(None, "resize"), ["Narrower"]);
        assert_eq!(names(None, "LAUNCH"), ["Launcher"]);
        assert!(names(None, "nothing").is_empty());
    }

    #[test]
    fn numbers_sort_by_value() {
        let binds = [10, 2, 1].map(|n| bind(&format!("w.{n}"), &format!("Workspace {n}"), "x"));
        let names: Vec<_> = listed(&binds, Mod::Super, None, "")
            .into_iter()
            .map(|bind| bind.name)
            .collect();
        assert_eq!(names, ["Workspace 1", "Workspace 2", "Workspace 10"]);
    }
}
