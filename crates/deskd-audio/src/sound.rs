//! Reads and changes volumes and devices with pactl.

use std::collections::BTreeMap;

use anyhow::Result;
use deskd_core::command::output;
use deskd_core::text::clean;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Output,
    Input,
    App,
}

impl Kind {
    /// As in pactl's commands.
    fn name(self) -> &'static str {
        match self {
            Self::Output => "sink",
            Self::Input => "source",
            Self::App => "sink-input",
        }
    }
}

/// Something with a volume.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    /// What pactl's commands take: a device's name, or a stream's number.
    pub target: String,
    pub label: String,
    /// In percent.
    pub volume: u32,
    pub muted: bool,
}

impl Entry {
    /// Tells it from all others.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind.name(), self.target)
    }

    pub fn volume_command(&self) -> Vec<String> {
        let action = format!("set-{}-volume", self.kind.name());
        vec![action, self.target.clone(), format!("{}%", self.volume)]
    }

    pub fn mute_command(&self) -> Vec<String> {
        let action = format!("set-{}-mute", self.kind.name());
        let on = if self.muted { "1" } else { "0" };
        vec![action, self.target.clone(), on.into()]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub outputs: Vec<Entry>,
    pub inputs: Vec<Entry>,
    pub apps: Vec<Entry>,
    /// The names of the devices in use.
    pub output: Option<String>,
    pub input: Option<String>,
    /// The numbers of what plays, and of what records.
    playing: Vec<u32>,
    recording: Vec<u32>,
}

impl Sound {
    /// Make a device the default, and move what plays or records to it.
    pub fn use_commands(&self, device: &Entry) -> Vec<Vec<String>> {
        let (streams, stream) = match device.kind {
            Kind::Input => (&self.recording, "source-output"),
            _ => (&self.playing, "sink-input"),
        };
        let default = format!("set-default-{}", device.kind.name());
        let mut commands = vec![vec![default, device.target.clone()]];
        commands.extend(streams.iter().map(|number| {
            let action = format!("move-{stream}");
            vec![action, number.to_string(), device.target.clone()]
        }));
        commands
    }
}

pub fn read() -> Result<Sound> {
    let ask = |what| output(&["timeout", "3", "pactl", "-f", "json", what]);
    parse(&ask("list")?, &ask("info")?)
}

/// Whether a line of `pactl subscribe` matters. Every run of pactl is a new client, so
/// reading again after those would never end.
pub fn is_change(line: &str) -> bool {
    let what = line.split_once(" on ").map(|(_, what)| what);
    let what = what.and_then(|what| what.split_whitespace().next());
    [
        "sink",
        "source",
        "sink-input",
        "source-output",
        "server",
        "card",
    ]
    .contains(&what.unwrap_or_default())
}

#[derive(Deserialize)]
struct Listing {
    sinks: Vec<Device>,
    sources: Vec<Device>,
    sink_inputs: Vec<Stream>,
    source_outputs: Vec<Recording>,
}

#[derive(Deserialize)]
struct Device {
    name: String,
    description: Option<String>,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    volume: BTreeMap<String, Channel>,
    /// The output whose sound this records. Empty for microphones.
    monitor_source: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    volume: BTreeMap<String, Channel>,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Recording {
    index: u32,
}

#[derive(Deserialize)]
struct Channel {
    value_percent: String,
}

#[derive(Deserialize)]
struct Info {
    default_sink_name: Option<String>,
    default_source_name: Option<String>,
}

fn parse(listing: &str, info: &str) -> Result<Sound> {
    let listing: Listing = serde_json::from_str(listing)?;
    let info: Info = serde_json::from_str(info)?;
    let devices = |kind, devices: Vec<Device>| {
        let mut entries: Vec<Entry> = devices
            .into_iter()
            .map(|device| {
                let label = device.description.filter(|text| !text.is_empty());
                Entry {
                    kind,
                    label: clean(label.as_ref().unwrap_or(&device.name)),
                    volume: loudest(&device.volume),
                    muted: device.mute,
                    target: device.name,
                }
            })
            .collect();
        entries.sort_by_key(|entry| entry.label.to_lowercase());
        entries
    };
    let mut inputs = listing.sources;
    inputs.retain(|source| source.monitor_source.as_ref().is_none_or(String::is_empty));
    Ok(Sound {
        playing: listing.sink_inputs.iter().map(|s| s.index).collect(),
        recording: listing.source_outputs.iter().map(|s| s.index).collect(),
        outputs: devices(Kind::Output, listing.sinks),
        inputs: devices(Kind::Input, inputs),
        apps: apps(&listing.sink_inputs),
        output: info.default_sink_name,
        input: info.default_source_name,
    })
}

fn loudest(channels: &BTreeMap<String, Channel>) -> u32 {
    let percents = channels.values().map(|channel| &channel.value_percent);
    percents
        .filter_map(|text| text.trim().trim_end_matches('%').parse().ok())
        .max()
        .unwrap_or(0)
}

fn apps(streams: &[Stream]) -> Vec<Entry> {
    let names: Vec<String> = streams.iter().map(app_name).collect();
    let mut apps: Vec<(u32, Entry)> = streams
        .iter()
        .zip(&names)
        .map(|(stream, name)| {
            let media = clean(stream.properties.get("media.name").map_or("", |m| m));
            let is_alone = names.iter().filter(|other| *other == name).count() == 1;
            let label = if is_alone || media.is_empty() {
                name.clone()
            } else {
                format!("{name}: {media}")
            };
            let entry = Entry {
                kind: Kind::App,
                target: stream.index.to_string(),
                label,
                volume: loudest(&stream.volume),
                muted: stream.mute,
            };
            (stream.index, entry)
        })
        .collect();
    apps.sort_by_key(|(index, entry)| (entry.label.to_lowercase(), *index));
    apps.into_iter().map(|(_, entry)| entry).collect()
}

fn app_name(stream: &Stream) -> String {
    let find = |key| stream.properties.get(key).filter(|text| !text.is_empty());
    let name = find("application.name")
        .or_else(|| find("application.process.binary"))
        .or_else(|| find("media.name"));
    let name = name.map_or_else(|| format!("Stream {}", stream.index), |name| clean(name));
    // ALSA programs all have the same name, with their own inside.
    let program = name
        .strip_prefix("ALSA plug-in [")
        .and_then(|name| name.strip_suffix(']'))
        .filter(|name| !name.is_empty());
    program.map_or(name.clone(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn volume(percents: &[u32]) -> Value {
        let channels = percents.iter().enumerate();
        channels
            .map(|(n, p)| (format!("ch{n}"), json!({"value_percent": format!("{p}%")})))
            .collect()
    }

    fn stream(index: u32, name: &str, media: &str) -> Value {
        json!({"index": index, "mute": false, "volume": volume(&[50]),
               "properties": {"application.name": name, "media.name": media}})
    }

    fn sound(streams: &[Value]) -> Sound {
        let listing = json!({
            "sinks": [
                {"name": "spk", "description": "Speaker", "mute": true, "volume": volume(&[40, 49])},
                {"name": "hp", "description": "Headphones", "mute": false, "volume": volume(&[130])},
            ],
            "sources": [
                {"name": "spk.monitor", "description": "Monitor of Speaker",
                 "monitor_source": "spk", "mute": false, "volume": volume(&[100])},
                {"name": "mic", "description": "Mic", "monitor_source": "", "mute": false,
                 "volume": volume(&[70])},
            ],
            "sink_inputs": streams,
            "source_outputs": [{"index": 3}],
        });
        let info = json!({"default_sink_name": "spk", "default_source_name": "mic"});
        parse(&listing.to_string(), &info.to_string()).unwrap()
    }

    fn some() -> Sound {
        sound(&[
            stream(9, "Firefox", "Song"),
            stream(10, "Firefox", "Call"),
            stream(7, "ALSA plug-in [java]", ""),
        ])
    }

    #[test]
    fn lists_devices_without_monitors() {
        let sound = some();
        let outputs = sound.outputs.iter();
        let outputs: Vec<_> = outputs
            .map(|e| (e.label.as_str(), e.volume, e.muted))
            .collect();
        assert_eq!(outputs, [("Headphones", 130, false), ("Speaker", 49, true)]);
        let inputs: Vec<_> = sound.inputs.iter().map(|e| e.target.as_str()).collect();
        assert_eq!(inputs, ["mic"]);
        assert_eq!(sound.output.as_deref(), Some("spk"));
        assert_eq!(sound.input.as_deref(), Some("mic"));
    }

    #[test]
    fn tells_apps_with_the_same_name_apart() {
        let labels: Vec<_> = some().apps.into_iter().map(|e| e.label).collect();
        assert_eq!(labels, ["Firefox: Call", "Firefox: Song", "java"]);
    }

    #[test]
    fn app_names_stay_on_one_line() {
        let sound = sound(&[stream(1, "a\nb\x1b[31m$(id)", "")]);
        assert_eq!(sound.apps[0].label, "a b [31m$(id)");
    }

    #[test]
    fn broken_output_is_an_error() {
        for text in ["", "not json", "[]", "{}"] {
            assert!(parse(text, "{}").is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_new_default_takes_the_streams_along() {
        let sound = some();
        let commands = |device| -> Vec<String> {
            let commands = sound.use_commands(device);
            commands.iter().map(|words| words.join(" ")).collect()
        };
        assert_eq!(
            commands(&sound.outputs[0]),
            [
                "set-default-sink hp",
                "move-sink-input 9 hp",
                "move-sink-input 10 hp",
                "move-sink-input 7 hp"
            ]
        );
        assert_eq!(
            commands(&sound.inputs[0]),
            ["set-default-source mic", "move-source-output 3 mic"]
        );
    }

    #[test]
    fn own_runs_of_pactl_are_not_changes() {
        assert!(!is_change("Event 'new' on client #5"));
        assert!(is_change("Event 'change' on sink-input #7"));
        assert!(is_change("Event 'change' on server"));
    }
}
