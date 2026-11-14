//! What the machine we run on is - its OS, its CPU, its RAM - and whether it
//! may be throttling: for a log's header, a bug or performance report, a
//! benchmark's record.

mod power;

pub use power::*;

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
use utils::{OptionExt, Result, ResultExt};

/// The OS's name and version, e.g. "Windows 11 (26200)".
pub fn os_name_and_version() -> Result<String> {
    Ok(format!(
        "{} {}",
        System::name().context("reading the OS's name")?,
        System::os_version().context("reading the OS's version")?
    ))
}

pub fn kernel_version() -> Result<String> {
    System::kernel_version().context("reading the kernel's version")
}

/// The first CPU's brand, as the OS names it.
pub fn cpu_brand() -> Result<String> {
    let system =
        System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing()))
            .context("reading the CPU")?;
    Ok(system
        .cpus()
        .first()
        .context("reading the CPU's name")?
        .brand()
        .trim()
        .to_owned())
}

pub fn total_ram_bytes() -> Result<u64> {
    let system = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
    )
    .context("reading the RAM")?;
    Ok(system.total_memory())
}

/// This process's resident memory, in bytes, where the OS tells it: what the
/// user sees in their task manager.
pub fn resident_bytes() -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map(|process| process.memory())
}
