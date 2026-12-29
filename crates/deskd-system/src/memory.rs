//! What the memory menu shows.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use deskd_ui::menu::Card;

use crate::menu::{Reading, Subject, SystemMenu, UPDATE, detail};
use crate::stats::{self, Process, size};

pub type MemoryMenu = SystemMenu<Memory>;

pub struct Memory {
    detail: deskd_ui::gtk4::Label,
}

impl Subject for Memory {
    type Data = (stats::Memory, Vec<Process>);

    const NAME: &'static str = "memory";
    const TITLE: &'static str = "Memory";
    const FIRST: Duration = UPDATE;

    fn new(_: &Path) -> Self {
        Self { detail: detail() }
    }

    fn build(&self, card: &Card) {
        card.append(&self.detail);
    }

    fn read(root: &Path) -> Result<Self::Data> {
        let memory = stats::Memory::read(root)?;
        Ok((memory, stats::largest_first(stats::processes(root))))
    }

    fn processes((_, processes): &Self::Data) -> &[Process] {
        processes
    }

    fn start(&self, data: Self::Data) -> Reading {
        self.update(data)
    }

    fn update(&self, (memory, processes): Self::Data) -> Reading {
        let used = memory.total.saturating_sub(memory.available);
        let percent = used as f64 / memory.total.max(1) as f64 * 100.0;
        self.detail.set_text(&format!(
            "Cache {}   Swap {} / {}",
            size(memory.cached),
            size(memory.swap.saturating_sub(memory.swap_free)),
            size(memory.swap)
        ));
        Reading {
            total: format!("{} / {}   {percent:.0}%", size(used), size(memory.total)),
            percent,
            processes: processes
                .into_iter()
                .map(|process| (size(process.memory), process))
                .collect(),
        }
    }
}
