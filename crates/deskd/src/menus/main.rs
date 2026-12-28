//! The part of deskd that shows the menus. Run it through `deskd`, which checks the
//! arguments.

mod daemon;
mod registry;

use std::env;
use std::process::ExitCode;

use anyhow::{Result, bail};
use deskd_core::paths::Paths;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("deskd: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let paths = Paths::from_env()?;
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["daemon"] => daemon::run(paths)?,
        ["config", "check"] => {
            let mistakes = registry::check(&paths);
            mistakes.iter().for_each(|mistake| eprintln!("{mistake}"));
            if !mistakes.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
        ["import"] => {
            let imported = registry::import(&paths)?;
            println!(
                "{}",
                if imported.is_empty() {
                    "Nothing to import".to_owned()
                } else {
                    format!("Imported: {}", imported.join(", "))
                }
            );
        }
        _ => bail!("use the deskd command"),
    }
    Ok(ExitCode::SUCCESS)
}
