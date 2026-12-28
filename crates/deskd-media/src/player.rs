//! The player's buttons and title. `playerctl` knows which player is meant.

use std::io;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use deskd_core::command;
use deskd_core::field::{Field, Printer};
use deskd_core::follow::Follow;

/// How long to wait before starting `playerctl` again after it ended.
const AGAIN: Duration = Duration::from_secs(2);
const TITLE: &str = "{{artist}} - {{title}}";
/// The title always takes this many characters, so that the bar doesn't move.
const WIDTH: usize = 24;

#[derive(Clone, Copy)]
pub enum Button {
    Previous,
    Play,
    Next,
}

/// Show a button while there is a player.
pub fn run_button(button: Button) -> Result<()> {
    run(&["status"], |status| button_field(button, status))
}

/// Show the title while there is one.
pub fn run_info() -> Result<()> {
    run(&["metadata", "--format", TITLE], title_field)
}

fn run(question: &[&str], field: impl Fn(&str) -> Field) -> Result<()> {
    let mut printer = Printer::default();
    // Following prints nothing while there is no player.
    let now = command::output(&[&["playerctl"], question].concat()).unwrap_or_default();
    printer.print(&field(now.trim_end_matches('\n')))?;
    loop {
        follow(question, |line| printer.print(&field(line)))?;
        printer.print(&field(""))?;
        thread::sleep(AGAIN);
    }
}

fn follow(question: &[&str], mut each: impl FnMut(&str) -> io::Result<()>) -> io::Result<()> {
    for line in Follow::start(&[&["playerctl", "--follow"], question].concat())? {
        each(&line)?;
    }
    Ok(())
}

fn nothing() -> Field {
    // The style collapses this one.
    Field {
        class: vec!["empty"],
        ..Field::default()
    }
}

fn button_field(button: Button, status: &str) -> Field {
    if status.is_empty() {
        return nothing();
    }
    let icon = match button {
        Button::Previous => "\u{f04a}",
        Button::Next => "\u{f04e}",
        Button::Play if status == "Playing" => "\u{f04c}",
        Button::Play => "\u{f04b}",
    };
    Field {
        text: icon.to_owned(),
        tooltip: None,
        class: vec!["player"],
    }
}

fn title_field(title: &str) -> Field {
    if title.chars().all(|c| c.is_whitespace() || c == '-') {
        return nothing();
    }
    let text = if title.chars().count() > WIDTH {
        title.chars().take(WIDTH - 1).chain(['…']).collect()
    } else {
        format!("{title:WIDTH$}")
    };
    Field {
        text,
        tooltip: Some(title.to_owned()),
        class: vec!["player"],
    }
}

/// The line for the lock screen, or nothing unless something plays.
pub fn now_playing() -> String {
    if !command::output(&["playerctl", "status"]).is_ok_and(|status| status.trim() == "Playing") {
        return String::new();
    }
    let format = "♪ {{markup_escape(artist)}} — {{markup_escape(title)}}";
    command::output(&["playerctl", "metadata", "--format", format]).unwrap_or_default()
}

/// Bring the player's window to the front. Some players ignore it.
pub fn raise() -> Result<()> {
    let players = command::output(&["playerctl", "--list-all"]).unwrap_or_default();
    let Some(player) = players.lines().next() else {
        return Ok(());
    };
    let name = format!("org.mpris.MediaPlayer2.{player}");
    let words = ["busctl", "--user", "call", &name, "/org/mpris/MediaPlayer2"];
    command::run(&[&words[..], &["org.mpris.MediaPlayer2", "Raise"]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_padded_and_shortened() {
        assert_eq!(title_field("A - B").text, "A - B                   ");
        assert_eq!(
            title_field("123456789012345678901234").text,
            "123456789012345678901234"
        );
        assert_eq!(
            title_field("1234567890123456789012345").text,
            "12345678901234567890123…"
        );
        for title in ["", " - ", "\t-"] {
            assert_eq!(title_field(title), nothing());
        }
    }
}
