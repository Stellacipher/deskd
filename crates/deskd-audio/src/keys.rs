//! The volume and mute keys.

use anyhow::{Context, Result};
use deskd_core::command::{osd, output, run};

const SPEAKERS: &str = "@DEFAULT_AUDIO_SINK@";
const MICROPHONE: &str = "@DEFAULT_AUDIO_SOURCE@";

/// Make it louder (up) or quieter, and show the volume.
pub fn change_volume(up: bool) -> Result<()> {
    if up {
        run(&["wpctl", "set-volume", "-l", "1.0", SPEAKERS, "5%+"])?;
    } else {
        run(&["wpctl", "set-volume", SPEAKERS, "5%-"])?;
    }
    show_volume().map(|_| ())
}

/// Mute the speakers or not, and show it, also on the keyboard's light.
pub fn toggle_mute() -> Result<()> {
    run(&["wpctl", "set-mute", SPEAKERS, "toggle"])?;
    let muted = show_volume()?;
    // logind lets the active session set lights without root. Many keyboards have none.
    let _ = run(&[
        "busctl",
        "call",
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.login1.Session",
        "SetBrightness",
        "ssu",
        "leds",
        "platform::mute",
        if muted { "1" } else { "0" },
    ]);
    Ok(())
}

/// Mute the microphone or not. The kernel sets its light.
pub fn toggle_microphone() -> Result<()> {
    run(&["wpctl", "set-mute", MICROPHONE, "toggle"])?;
    let (_, muted) = volume(MICROPHONE)?;
    osd(
        "volume",
        "mic",
        "Microphone",
        if muted { "Muted" } else { "Unmuted" },
        None,
    )
}

/// Returns whether the speakers are muted.
fn show_volume() -> Result<bool> {
    let (percent, muted) = volume(SPEAKERS)?;
    if muted {
        osd("volume", "volume", "Volume", "Muted", Some(0))?;
    } else {
        osd(
            "volume",
            "volume",
            "Volume",
            &format!("{percent}%"),
            Some(percent),
        )?;
    }
    Ok(muted)
}

fn volume(device: &str) -> Result<(u32, bool)> {
    let text = output(&["wpctl", "get-volume", device])?;
    parse(&text).with_context(|| format!("wpctl said {text:?}"))
}

/// Reads "Volume: 0.45 [MUTED]" as percent, and whether it is muted.
fn parse(text: &str) -> Option<(u32, bool)> {
    let volume: f64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(((volume * 100.0).round() as u32, text.contains("[MUTED]")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_volume() {
        assert_eq!(parse("Volume: 0.45\n"), Some((45, false)));
        assert_eq!(parse("Volume: 1.00 [MUTED]\n"), Some((100, true)));
        assert_eq!(parse("Volume: 0.29\n"), Some((29, false)));
        assert_eq!(parse("nonsense"), None);
    }
}
