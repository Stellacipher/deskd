//! The brightness keys.

use anyhow::{Context, Result};
use deskd_core::command::{osd, output, run};

/// Make the screen brighter (up) or darker, and show how bright it is.
pub fn change_brightness(up: bool) -> Result<()> {
    run(&["brightnessctl", "set", if up { "5%+" } else { "5%-" }])?;
    let text = output(&["brightnessctl", "-m"])?;
    let percent = parse(&text).with_context(|| format!("brightnessctl said {text:?}"))?;
    osd(
        "brightness",
        "brightness",
        "Brightness",
        &format!("{percent}%"),
        Some(percent),
    )
}

/// Reads "name,backlight,500,35%,1400" as percent.
fn parse(text: &str) -> Option<u32> {
    text.lines()
        .next()?
        .split(',')
        .nth(3)?
        .strip_suffix('%')?
        .parse()
        .ok()
}
