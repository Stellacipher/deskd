//! The `deskd` command. Without GTK, so that it is quick: `deskd-menus` does the rest.

use std::io::ErrorKind;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, ExitCode};
use std::time::{Duration, Instant};
use std::{env, io, thread};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_core::{field, ipc};
use deskd_look::theme;
use deskd_look::wallpaper::{self, Target};
use deskd_media::Button;
use deskd_power::log::{sample, totals};
use deskd_power::warn;

const SERVICE: &str = "deskd.service";
/// How long the daemon may take to start.
const PATIENCE: Duration = Duration::from_secs(3);

/// The desktop's menus and background jobs
#[derive(Parser)]
#[command(version)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Keep the menus ready; run by deskd.service
    Daemon,
    /// Open a menu, or close it if it is open
    Toggle { menu: String },
    /// Open a menu
    Open {
        /// Its name, which can follow the menus that Back leads to: control/settings/theme
        menu: String,
        /// The row to select
        row: Option<String>,
    },
    /// Print a field for Waybar whenever it changes
    Bar { field: Field },
    /// Change the volume, or mute the speakers
    Volume { change: Volume },
    /// Mute the microphone, or not
    Mic { change: Mic },
    /// Change the screen's brightness
    Brightness { change: Brightness },
    /// Switch to a theme of themes.toml
    Theme { name: String },
    /// Set the image of the desktop or the lock screen
    Wallpaper {
        target: Wallpaper,
        /// An image, or nothing for a random one from ~/Pictures/Wallpapers
        image: Option<PathBuf>,
    },
    /// Do something with the player
    Media { action: Media },
    /// Open or close the notification panel
    Notifications,
    /// Print a line for the lock screen
    Lock { line: LockLine },
    /// Run a background job once; for its systemd unit
    Run {
        #[command(subcommand)]
        job: Job,
    },
    /// Show which programs used the battery
    BatteryReport {
        #[arg(default_value_t = 7)]
        days: u32,
    },
    /// Work with the settings in ~/.config/deskd
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Take over the settings of the menus that deskd replaces
    Import,
}

#[derive(Clone, Copy, ValueEnum)]
enum Field {
    Clock,
    Weather,
    Cpu,
    MediaPrev,
    MediaPlay,
    MediaNext,
    MediaInfo,
    Bell,
}

#[derive(Clone, Copy, ValueEnum)]
enum Volume {
    Up,
    Down,
    Mute,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mic {
    Mute,
}

#[derive(Clone, Copy, ValueEnum)]
enum Brightness {
    Up,
    Down,
}

#[derive(Clone, Copy, ValueEnum)]
enum Wallpaper {
    Desktop,
    Lockscreen,
    /// Give both an image if their link is broken; for when the desktop starts
    Repair,
}

#[derive(Clone, Copy, ValueEnum)]
enum Media {
    /// Bring its window to the front
    Raise,
}

#[derive(Clone, Copy, ValueEnum)]
enum LockLine {
    Weather,
    NowPlaying,
}

#[derive(Subcommand)]
enum Job {
    /// Note the programs that use the battery
    BatteryLog,
    /// Warn about a low battery, and suspend at 2%
    BatteryWarn {
        /// Only print what it would do
        #[arg(long)]
        dry_run: bool,
    },
    /// Tell what the last automatic updates did
    UpdateNotify,
    /// Install, hold and release packages: ACTION SOURCE KEY …; for the menu
    #[command(hide = true)]
    UpdateInstall { steps: Vec<String> },
    /// Turn automatic updates on or off; for the menu
    #[command(hide = true)]
    UpdateAuto {
        #[arg(action = clap::ArgAction::Set)]
        on: bool,
    },
    /// Show a notification, and its details if it is clicked
    #[command(hide = true)]
    UpdateClick {
        urgency: String,
        title: String,
        body: String,
        details: String,
    },
    /// Scan for viruses in this terminal; for the menu
    #[command(hide = true)]
    ClamavScan {
        #[command(subcommand)]
        target: Scan,
    },
    /// Update the virus database; for the menu
    #[command(hide = true)]
    ClamavUpdate,
    /// Try a change of the displays, and undo it unless "keep" is typed; for the menu
    #[command(hide = true)]
    DisplayTrial { trial: String },
}

#[derive(Subcommand)]
enum Scan {
    Home,
    System,
    Path { path: PathBuf },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Name the file, line and problem of every mistake
    Check,
}

fn main() -> ExitCode {
    let result = match Arguments::parse().command {
        Command::Toggle { menu } => ask(&format!("toggle {menu}")),
        Command::Open { menu, row } => ask(&format!("open {menu} {}", row.unwrap_or_default())),
        Command::Bar { field } => run_field(field),
        Command::Volume { change: Volume::Up } => deskd_audio::change_volume(true),
        Command::Volume {
            change: Volume::Down,
        } => deskd_audio::change_volume(false),
        Command::Volume {
            change: Volume::Mute,
        } => deskd_audio::toggle_mute(),
        Command::Mic { change: Mic::Mute } => deskd_audio::toggle_microphone(),
        Command::Brightness { change } => {
            deskd_power::change_brightness(matches!(change, Brightness::Up))
        }
        Command::Theme { name } => Paths::from_env()
            .and_then(|paths| theme::switch(&paths, Hypr::from_env().as_ref(), &name)),
        Command::Wallpaper { target, image } => set_wallpaper(target, image.as_deref()),
        Command::Media {
            action: Media::Raise,
        } => deskd_media::raise(),
        Command::Notifications => deskd_media::toggle_panel(),
        Command::Lock { line } => print_line(line),
        Command::Run { job } => run_job(job),
        Command::BatteryReport { days } => {
            Paths::from_env().and_then(|paths| totals::print(&paths, days))
        }
        Command::Daemon | Command::Config { .. } | Command::Import => become_menus(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("deskd: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn set_wallpaper(target: Wallpaper, image: Option<&Path>) -> Result<()> {
    let (paths, hypr) = (Paths::from_env()?, Hypr::from_env());
    let target = match target {
        Wallpaper::Desktop => Target::Desktop,
        Wallpaper::Lockscreen => Target::Lockscreen,
        Wallpaper::Repair => {
            wallpaper::repair(&paths);
            return Ok(());
        }
    };
    match image {
        Some(image) => wallpaper::set(&paths, hypr.as_ref(), target, image),
        None => wallpaper::set_random(&paths, hypr.as_ref(), target),
    }
}

fn run_job(job: Job) -> Result<()> {
    let paths = Paths::from_env()?;
    match job {
        Job::BatteryLog => sample::run_once(&paths),
        Job::BatteryWarn { dry_run } => warn::run_once(&paths, dry_run),
        Job::UpdateNotify => deskd_updates::report_automatic(&paths),
        Job::UpdateInstall { steps } => deskd_updates::install(&paths, &steps),
        Job::UpdateAuto { on } => deskd_updates::set_automatic(&paths, on),
        Job::UpdateClick {
            urgency,
            title,
            body,
            details,
        } => deskd_updates::show_and_wait(&urgency, &title, &body, &details),
        Job::ClamavScan { target } => deskd_clamav::scan(
            &paths,
            &match target {
                Scan::Home => deskd_clamav::Target::Home,
                Scan::System => deskd_clamav::Target::System,
                Scan::Path { path } => deskd_clamav::Target::Path(path),
            },
        ),
        Job::ClamavUpdate => deskd_clamav::update(),
        Job::DisplayTrial { trial } => deskd_display::run_trial(&paths, &trial),
    }
}

fn run_field(field: Field) -> Result<()> {
    field::end_with_reader();
    match field {
        Field::Clock => deskd_calendar::run_clock(&Paths::from_env()?),
        Field::Weather => deskd_weather::run_field(&Paths::from_env()?),
        Field::Cpu => deskd_system::run_cpu(),
        Field::MediaPrev => deskd_media::run_button(Button::Previous),
        Field::MediaPlay => deskd_media::run_button(Button::Play),
        Field::MediaNext => deskd_media::run_button(Button::Next),
        Field::MediaInfo => deskd_media::run_info(),
        Field::Bell => deskd_media::run_bell(),
    }
}

fn print_line(line: LockLine) -> Result<()> {
    let text = match line {
        LockLine::Weather => deskd_weather::line(&Paths::from_env()?),
        LockLine::NowPlaying => deskd_media::now_playing(),
    };
    // Nothing at all without a text, so that the lock screen leaves no gap.
    if !text.is_empty() {
        println!("{}", text.trim_end_matches('\n'));
    }
    Ok(())
}

/// Continue as `deskd-menus`, installed next to this program, with the same arguments.
fn become_menus() -> Result<()> {
    let program = env::current_exe()?.with_file_name("deskd-menus");
    let error = process::Command::new(&program)
        .args(env::args_os().skip(1))
        .exec();
    Err(error).with_context(|| program.display().to_string())
}

/// Ask the daemon for something. Starts it if necessary.
fn ask(request: &str) -> Result<()> {
    let socket = ipc::socket().context("XDG_RUNTIME_DIR is not set; is this a desktop session?")?;
    let mut answer = ipc::ask(&socket, request);
    if answer.as_ref().is_err_and(is_missing) {
        let start = process::Command::new("systemctl")
            .args(["--user", "start", SERVICE])
            .status();
        if !start.is_ok_and(|status| status.success()) {
            bail!("deskd isn't running, and {SERVICE} didn't start");
        }
        let start = Instant::now();
        while answer.as_ref().is_err_and(is_missing) && start.elapsed() < PATIENCE {
            thread::sleep(Duration::from_millis(20));
            answer = ipc::ask(&socket, request);
        }
    }
    let problem = answer.context("deskd didn't answer")?;
    if !problem.is_empty() {
        bail!(problem);
    }
    Ok(())
}

/// Whether nobody listens. The file stays when the daemon ends.
fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::ConnectionRefused
    )
}
