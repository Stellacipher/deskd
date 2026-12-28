//! What the computer is busy with: the CPU field in the bar, and the menus with the
//! processes that use the CPU and the memory.

mod control;
mod cpu;
mod field;
mod label;
mod memory;
mod menu;
mod stats;

pub use cpu::CpuMenu;
pub use field::run_cpu;
pub use memory::MemoryMenu;
