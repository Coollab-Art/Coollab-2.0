//! What the machine we run on is - its OS, its CPU, its RAM - whether it may
//! be throttling, and how much memory this process holds: for a log's
//! header, a bug or performance report, a benchmark's record.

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
/// user sees in their task manager. Cheap enough to ask every second: on
/// Windows, `sysinfo` would snapshot every process of the machine for it.
#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "Windows reports a process's memory through FFI only"
)]
pub fn process_resident_bytes() -> Result<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>())
        .internal_context("the memory counters' size fits a u32")?;
    // SAFETY: the current process's pseudo-handle, and `counters` a valid,
    // writable struct of the size given.
    let succeeded = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } != 0;
    if !succeeded {
        return Err(std::io::Error::last_os_error()).context("reading this process's memory");
    }
    Ok(counters.WorkingSetSize as u64)
}

/// This process's resident memory, in bytes, where the OS tells it: what the
/// user sees in their task manager.
#[cfg(not(target_os = "windows"))]
pub fn process_resident_bytes() -> Result<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};
    let mut system = System::new().context("reading this process's memory")?;
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    Ok(system
        .process(pid)
        .context("reading this process's memory")?
        .memory())
}
