//! The `deskd` command. Without GTK, so that it is quick: `deskd-menus` does the rest.

use std::io::ErrorKind;
use std::os::unix::process::CommandExt;
use std::process::{self, ExitCode};
use std::time::{Duration, Instant};
use std::{env, io, thread};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use deskd_core::ipc;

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
    Open { menu: String },
    /// Work with the settings in ~/.config/deskd
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Take over the settings of the menus that deskd replaces
    Import,
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Name the file, line and problem of every mistake
    Check,
}

fn main() -> ExitCode {
    let result = match Arguments::parse().command {
        Command::Toggle { menu } => ask(&format!("toggle {menu}")),
        Command::Open { menu } => ask(&format!("open {menu}")),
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
