//! What the memory menu shows.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use deskd_ui::menu::Card;

use crate::menu::{Reading, Subject, SystemMenu, UPDATE, detail};
use crate::stats::{self, size};

pub type MemoryMenu = SystemMenu<Memory>;

pub struct Memory {
    root: PathBuf,
    detail: deskd_ui::gtk4::Label,
}

impl Subject for Memory {
    const NAME: &'static str = "memory";
    const TITLE: &'static str = "Memory";
    const FIRST: Duration = UPDATE;

    fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            detail: detail(),
        }
    }

    fn build(&self, card: &Card) {
        card.append(&self.detail);
    }

    fn start(&self) -> Result<Reading> {
        self.read()
    }

    fn read(&self) -> Result<Reading> {
        let memory = stats::Memory::read(&self.root)?;
        let used = memory.total.saturating_sub(memory.available);
        let percent = used as f64 / memory.total.max(1) as f64 * 100.0;
        self.detail.set_text(&format!(
            "Cache {}   Swap {} / {}",
            size(memory.cached),
            size(memory.swap.saturating_sub(memory.swap_free)),
            size(memory.swap)
        ));
        let mut processes = stats::processes(&self.root);
        processes.sort_by_key(|process| std::cmp::Reverse(process.memory));
        Ok(Reading {
            total: format!("{} / {}   {percent:.0}%", size(used), size(memory.total)),
            percent,
            processes: processes
                .into_iter()
                .map(|process| (size(process.memory), process))
                .collect(),
        })
    }
}
