//! The desktop's menus and background jobs.

mod client;
mod daemon;
mod registry;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_pointer::settings::Store;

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
    match run(Arguments::parse().command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("deskd: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Daemon => daemon::run(Paths::from_env()?)?,
        Command::Toggle { menu } => client::ask("toggle", &menu)?,
        Command::Open { menu } => client::ask("open", &menu)?,
        Command::Config {
            command: ConfigCommand::Check,
        } => {
            let mistakes = registry::check(&Paths::from_env()?);
            mistakes.iter().for_each(|mistake| eprintln!("{mistake}"));
            if !mistakes.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Import => {
            let imported = Store::new(Paths::from_env()?, Hypr::from_env()).import()?;
            println!(
                "{}",
                if imported {
                    "Mouse and trackpad settings imported"
                } else {
                    "Nothing to import"
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
