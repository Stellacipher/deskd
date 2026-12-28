//! The displays that Hyprland lists, and what can be chosen for each.

use std::io;

use deskd_core::hypr::Hypr;
use serde::Deserialize;
use serde_json::Value;

use crate::rule::{Mode, Position, Rotation, Rule, Rules, Scale, Vrr};

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.6, 2.0];

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub id: i64,
    /// The port.
    pub name: String,
    pub description: String,
    width: u32,
    height: u32,
    refresh_rate: f64,
    scale: f64,
    transform: i64,
    #[serde(default)]
    pub focused: bool,
    pub disabled: bool,
    /// A display's number or name, or "none".
    mirror_of: Value,
    available_modes: Vec<String>,
    #[serde(default)]
    hardware_details: Details,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Details {
    vrr_capable: bool,
}

/// How a display is, or should be.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, serde::Serialize)]
pub struct State {
    pub rule: Rule,
    pub off: bool,
}

pub fn all(hypr: &Hypr) -> io::Result<Vec<Monitor>> {
    Ok(serde_json::from_value(hypr.query("monitors all")?)?)
}

impl Monitor {
    /// What rules call it: its description, or its port if that isn't unique.
    pub fn key(&self, all: &[Self]) -> String {
        let same = all.iter().filter(|m| m.description == self.description);
        if self.description.is_empty() || same.count() > 1 {
            self.name.clone()
        } else {
            format!("desc:{}", self.description)
        }
    }

    /// What its rule is saved as. One by hand can be for the port, but one for the
    /// description counts for more.
    pub fn rule_key(&self, all: &[Self], rules: &Rules) -> String {
        let key = self.key(all);
        if !rules.contains_key(&key) && rules.contains_key(&self.name) {
            self.name.clone()
        } else {
            key
        }
    }

    fn size(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }

    /// The refresh rate the way its modes name it.
    fn rate(&self) -> String {
        let off = |rate: &String| (rate.parse::<f64>().unwrap_or(0.0) - self.refresh_rate).abs();
        let rates = self.rates(&self.size()).into_iter();
        rates
            .min_by(|a, b| off(a).total_cmp(&off(b)))
            .unwrap_or_else(|| format!("{:.2}", self.refresh_rate))
    }

    /// Each resolution once, in the order Hyprland has them.
    fn sizes(&self) -> Vec<&str> {
        let mut sizes = Vec::new();
        for (size, _) in self.modes() {
            if !sizes.contains(&size) {
                sizes.push(size);
            }
        }
        sizes
    }

    /// The refresh rates of a resolution, the highest first.
    fn rates(&self, size: &str) -> Vec<String> {
        let modes = self.modes().filter(|(other, _)| *other == size);
        let mut rates: Vec<String> = modes.map(|(_, rate)| rate.to_owned()).collect();
        let number = |rate: &String| rate.parse::<f64>().unwrap_or(0.0);
        rates.sort_by(|a, b| number(b).total_cmp(&number(a)));
        rates.dedup();
        rates
    }

    fn modes(&self) -> impl Iterator<Item = (&str, &str)> {
        let modes = self.available_modes.iter();
        modes.filter_map(|mode| mode.trim_end_matches("Hz").split_once('@'))
    }

    /// The port of the display that this one mirrors.
    pub fn mirror(&self, all: &[Self]) -> Option<String> {
        let source = match &self.mirror_of {
            Value::String(source) => source.clone(),
            source => source.to_string(),
        };
        let mut all = all.iter();
        let found = all.find(|m| m.name == source || m.id.to_string() == source);
        found.map(|monitor| monitor.name.clone())
    }

    /// Its state now. Hyprland doesn't tell the position and variable refresh that it was
    /// given, so those come from the saved rule.
    pub fn state(&self, all: &[Self], saved: Option<&Rule>) -> State {
        let saved = saved.cloned().unwrap_or_default();
        if self.disabled {
            return State {
                rule: saved,
                off: true,
            };
        }
        let rule = Rule {
            mode: Mode::new(&self.size(), &self.rate()),
            scale: self.scale.try_into().unwrap_or_default(),
            rotation: Rotation::from_turns(self.transform).unwrap_or(saved.rotation),
            mirror: self.mirror(all).unwrap_or_default(),
            ..saved
        };
        State { rule, off: false }
    }

    /// How it differs from what it should be.
    pub fn mismatch(&self, all: &[Self], wanted: &State) -> Option<String> {
        let rule = &wanted.rule;
        if self.disabled != wanted.off {
            let to = if wanted.off { "off" } else { "on" };
            return Some(format!("The display did not turn {to}"));
        }
        if wanted.off {
            return None;
        }
        if self.mirror(all).unwrap_or_default() != rule.mirror {
            return Some("Mirroring did not change".into());
        }
        if !rule.mirror.is_empty() {
            return None;
        }
        if !rule.mode.is_preferred() && Mode::new(&self.size(), &self.rate()) != rule.mode {
            return Some(format!("The display did not switch to {} Hz", rule.mode));
        }
        if (self.scale - f64::from(rule.scale)).abs() > 0.01 {
            return Some(format!("The display did not accept scale {}", rule.scale));
        }
        (self.transform != rule.rotation.turns()).then(|| "The display did not rotate".into())
    }

    /// The other displays with a picture of their own.
    pub fn others<'a>(&self, all: &'a [Self]) -> Vec<&'a Self> {
        let others = all.iter().filter(|m| m.name != self.name);
        others
            .filter(|m| !m.disabled && m.mirror(all).is_none())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Size,
    Rate,
    Scale,
    Rotation,
    Vrr,
    Position,
    Mirror,
}

impl Field {
    pub const ALL: [(Self, &str); 7] = [
        (Self::Size, "Resolution"),
        (Self::Rate, "Refresh rate"),
        (Self::Scale, "Scale"),
        (Self::Rotation, "Rotation"),
        (Self::Vrr, "Variable refresh"),
        (Self::Position, "Position"),
        (Self::Mirror, "Mirror"),
    ];
}

/// The values of a field that can be chosen, and the one now.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub field: Field,
    /// (value, text)
    pub options: Vec<(String, String)>,
    pub value: String,
}

pub fn choices(monitor: &Monitor, all: &[Monitor], state: &State) -> Vec<Choice> {
    if state.off {
        return vec![];
    }
    let rule = &state.rule;
    let same = |text: &String| (text.clone(), text.clone());
    let sizes = monitor.sizes().into_iter();
    let mut found = vec![Choice {
        field: Field::Size,
        options: sizes
            .map(|size| (size.to_owned(), size.replace('x', " x ")))
            .collect(),
        value: rule.mode.size().to_owned(),
    }];
    let rates = monitor.rates(rule.mode.size());
    if rates.len() > 1 {
        found.push(Choice {
            field: Field::Rate,
            options: rates
                .into_iter()
                .map(|rate| (rate.clone(), format!("{rate} Hz")))
                .collect(),
            value: rule.mode.rate().to_owned(),
        });
    }
    let scales = scales(rule.mode.size());
    found.push(Choice {
        field: Field::Scale,
        options: scales
            .iter()
            .map(|scale| same(&scale.to_string()))
            .collect(),
        value: rule.scale.to_string(),
    });
    let fixed = |field, options: Vec<(String, &str)>, value| Choice {
        field,
        options: options
            .into_iter()
            .map(|(value, text)| (value, text.to_owned()))
            .collect(),
        value,
    };
    let rotations = Rotation::ALL
        .iter()
        .map(|(r, text)| (r.value().to_string(), *text));
    let rotation = rule.rotation.value().to_string();
    found.push(fixed(Field::Rotation, rotations.collect(), rotation));
    if monitor.hardware_details.vrr_capable {
        let vrrs = Vrr::ALL
            .iter()
            .map(|(v, text)| (v.value().to_owned(), *text));
        found.push(fixed(
            Field::Vrr,
            vrrs.collect(),
            rule.vrr.value().to_owned(),
        ));
    }
    let others = monitor.others(all);
    // Hyprland ignores the position of the first display.
    if rule.mirror.is_empty() && others.iter().any(|other| other.id < monitor.id) {
        let positions = Position::ALL
            .iter()
            .map(|(p, text)| (p.value().to_owned(), *text));
        let position = rule.position.value().to_owned();
        found.push(fixed(Field::Position, positions.collect(), position));
    }
    if !others.is_empty() {
        let mut options = vec![(String::new(), "Off".to_owned())];
        options.extend(others.iter().map(|other| same(&other.name)));
        found.push(Choice {
            field: Field::Mirror,
            options,
            value: rule.mirror.clone(),
        });
    }
    found
}

/// The rule with a value from `choices` set.
pub fn choose(monitor: &Monitor, rule: &Rule, field: Field, value: &str) -> Rule {
    let mut rule = rule.clone();
    match field {
        Field::Size => {
            let rates = monitor.rates(value);
            let rate = rates.first().map_or("", |rate| rate);
            rule.mode = Mode::new(value, rate);
            if !scales(value).contains(&rule.scale) {
                rule.scale = Scale::default();
            }
        }
        Field::Rate => rule.mode = Mode::new(rule.mode.size(), value),
        Field::Scale => {
            let scale = value.parse::<f64>().ok();
            rule.scale = scale.and_then(|s| s.try_into().ok()).unwrap_or(rule.scale);
        }
        Field::Rotation => rule.rotation = pick(Rotation::ALL, |r| r.value().to_string(), value),
        Field::Vrr => rule.vrr = pick(Vrr::ALL, |v| v.value().to_owned(), value),
        Field::Position => rule.position = pick(Position::ALL, |p| p.value().to_owned(), value),
        Field::Mirror => value.clone_into(&mut rule.mirror),
    }
    rule
}

fn pick<T: Copy + Default>(all: &[(T, &str)], name: fn(T) -> String, value: &str) -> T {
    let mut all = all.iter().map(|(option, _)| *option);
    all.find(|option| name(*option) == value)
        .unwrap_or_default()
}

/// The scales that give a whole number of logical pixels.
fn scales(size: &str) -> Vec<Scale> {
    let sides: Vec<f64> = size
        .split('x')
        .filter_map(|side| side.parse().ok())
        .collect();
    let is_whole = |scale: f64| {
        let mut sides = sides.iter().map(|side| side / scale);
        sides.all(|side| (side - side.round()).abs() < 1e-6)
    };
    let scales = SCALES.into_iter().filter(|scale| is_whole(*scale));
    scales.filter_map(|scale| scale.try_into().ok()).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn monitor(name: &str, id: i64, changes: Value) -> Monitor {
        let mut monitor = json!({
            "id": id, "name": name, "description": format!("Maker {name}"),
            "width": 1920, "height": 1200, "refreshRate": 60.01, "scale": 1, "transform": 0,
            "disabled": false, "mirrorOf": "none",
            "availableModes": ["1920x1200@60.01Hz", "1920x1080@60.01Hz", "1920x1080@144.00Hz"],
            "hardwareDetails": {"vrrCapable": true},
        });
        for (key, value) in changes.as_object().unwrap() {
            monitor[key] = value.clone();
        }
        serde_json::from_value(monitor).unwrap()
    }

    fn one(changes: Value) -> Monitor {
        monitor("eDP-1", 0, changes)
    }

    fn rule(mode: &str, scale: f64) -> Rule {
        Rule {
            mode: mode.to_owned().try_into().unwrap(),
            scale: scale.try_into().unwrap(),
            ..Rule::default()
        }
    }

    #[test]
    fn modes_group_their_rates() {
        let monitor = one(json!({}));
        assert_eq!(monitor.sizes(), ["1920x1200", "1920x1080"]);
        assert_eq!(monitor.rates("1920x1080"), ["144.00", "60.01"]);
    }

    #[test]
    fn scales_must_divide_cleanly() {
        let texts = |size| -> Vec<String> { scales(size).iter().map(Scale::to_string).collect() };
        assert_eq!(texts("1920x1200"), ["1", "1.25", "1.5", "1.6", "2"]);
        assert_eq!(texts("2560x1440"), ["1", "1.25", "1.6", "2"]);
    }

    #[test]
    fn the_key_is_the_port_if_descriptions_repeat() {
        let same = json!({"description": "Same"});
        let (a, b) = (monitor("DP-1", 1, same.clone()), monitor("DP-2", 2, same));
        assert_eq!(a.key(&[a.clone(), b]), "DP-1");
        assert_eq!(a.key(std::slice::from_ref(&a)), "desc:Same");
        let rules = |keys: &[&str]| {
            keys.iter()
                .map(|key| (key.to_string(), Rule::default()))
                .collect()
        };
        let key = |keys| a.rule_key(std::slice::from_ref(&a), &rules(keys));
        assert_eq!(key(&[]), "desc:Same");
        assert_eq!(key(&["DP-1"]), "DP-1");
        assert_eq!(key(&["DP-1", "desc:Same"]), "desc:Same");
        let nameless = one(json!({"description": ""}));
        assert_eq!(nameless.key(std::slice::from_ref(&nameless)), "eDP-1");
    }

    #[test]
    fn the_state_joins_what_is_with_what_was_saved() {
        let monitor = one(json!({"height": 1080, "refreshRate": 143.998, "scale": 1.5,
                                 "transform": 1}));
        let saved = Rule {
            position: Position::Left,
            vrr: Vrr::Fullscreen,
            ..Rule::default()
        };
        let state = monitor.state(std::slice::from_ref(&monitor), Some(&saved));
        let expected = Rule {
            rotation: Rotation::Quarter,
            position: Position::Left,
            vrr: Vrr::Fullscreen,
            ..rule("1920x1080@144.00", 1.5)
        };
        assert_eq!((state.rule, state.off), (expected, false));
        let off = one(json!({"disabled": true, "width": 0, "height": 0}));
        let state = off.state(std::slice::from_ref(&off), None);
        assert_eq!((state.rule, state.off), (Rule::default(), true));
    }

    #[test]
    fn a_mirror_goes_by_number_or_name() {
        for source in [json!("0"), json!(0), json!("eDP-1")] {
            let all = [
                one(json!({})),
                monitor("DP-1", 1, json!({"mirrorOf": source})),
            ];
            assert_eq!(all[1].mirror(&all).as_deref(), Some("eDP-1"));
        }
    }

    fn labels(monitor: &Monitor, all: &[Monitor], change: fn(&mut State)) -> Vec<Field> {
        let mut state = monitor.state(all, None);
        change(&mut state);
        let choices = choices(monitor, all, &state).into_iter();
        choices.map(|choice| choice.field).collect()
    }

    #[test]
    fn only_offers_what_there_is_to_choose() {
        use Field::*;
        let single = one(json!({}));
        let all = std::slice::from_ref(&single);
        assert_eq!(labels(&single, all, |_| {}), [Size, Scale, Rotation, Vrr]);
        let fast = one(json!({"height": 1080}));
        assert!(labels(&fast, all, |_| {}).contains(&Rate));
        assert_eq!(labels(&single, all, |state| state.off = true), []);

        let two = [one(json!({})), monitor("DP-1", 1, json!({}))];
        assert!(labels(&two[1], &two, |_| {}).ends_with(&[Position, Mirror]));
        assert!(!labels(&two[0], &two, |_| {}).contains(&Position));
        let mirroring = |state: &mut State| state.rule.mirror = "eDP-1".into();
        assert!(!labels(&two[1], &two, mirroring).contains(&Position));

        // One that is off, or mirrors this one, doesn't count.
        for change in [json!({"disabled": true}), json!({"mirrorOf": "0"})] {
            let all = [one(json!({})), monitor("DP-1", 1, change)];
            assert!(all[0].others(&all).is_empty());
        }
    }

    #[test]
    fn choosing() {
        let monitor = one(json!({"availableModes":
            ["1920x1200@60.01Hz", "1920x1080@60.01Hz", "1920x1080@144.00Hz", "2560x1440@60.00Hz"]}));
        let old = rule("1920x1200@60.01", 1.5);
        let new = choose(&monitor, &old, Field::Size, "1920x1080");
        assert_eq!(new, rule("1920x1080@144.00", 1.5));
        let new = choose(&monitor, &old, Field::Size, "2560x1440");
        assert_eq!(new, rule("2560x1440@60.00", 1.0), "1.5 doesn't divide 2560");
        let old = rule("1920x1080@144.00", 1.0);
        let new = choose(&monitor, &old, Field::Rate, "60.01");
        assert_eq!(new, rule("1920x1080@60.01", 1.0));
        let new = choose(&monitor, &old, Field::Rotation, "90");
        assert_eq!(new.rotation, Rotation::Quarter);
        assert_eq!(
            choose(&monitor, &old, Field::Scale, "1.25")
                .scale
                .to_string(),
            "1.25"
        );
    }

    #[test]
    fn notices_what_did_not_change() {
        let monitor = one(json!({"scale": 1.5}));
        let all = std::slice::from_ref(&monitor);
        let problem = |rule| monitor.mismatch(all, &State { rule, off: false });
        assert_eq!(problem(rule("1920x1200@60.01", 1.5)), None);
        assert_eq!(problem(rule("preferred", 1.5)), None);
        let problem = problem(rule("1920x1200@60.01", 2.0));
        assert_eq!(problem.unwrap(), "The display did not accept scale 2");
    }
}
