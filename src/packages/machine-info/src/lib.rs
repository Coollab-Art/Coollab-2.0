//! What the machine we run on is - its OS, its CPU, its RAM - whether it may
//! be throttling, how much memory this process holds and how long a thread
//! of it ran: for a log's header, a bug or performance report, a benchmark's
//! record, telling a frame that worked from one that waited.

mod power;

pub use power::*;

use std::time::Duration;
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

/// How loaded the whole machine is, every app included.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MachineLoad {
    /// The fraction of its RAM in use, from 0 to 1.
    pub memory_used: f64,
    /// The fraction of its CPUs' time spent busy, all cores together, from 0
    /// to 1.
    pub cpu_busy: f64,
}

impl MachineLoad {
    /// Loaded enough to stall any app's thread: its memory nearly full, so the
    /// OS pages memory out and back in, or its CPUs nearly always busy.
    pub fn is_heavy(&self) -> bool {
        self.is_short_of_memory() || self.cpu_busy >= 0.9
    }

    pub fn is_short_of_memory(&self) -> bool {
        self.memory_used >= 0.9
    }

    /// The heavier of each part of the two.
    pub fn max(self, other: Self) -> Self {
        Self {
            memory_used: self.memory_used.max(other.memory_used),
            cpu_busy: self.cpu_busy.max(other.cpu_busy),
        }
    }
}

/// Measures the machine's load; each sample's CPU part covers the time since
/// the one before. Kept between samples: making one lists every CPU.
pub struct MachineLoadSampler {
    system: System,
}

impl MachineLoadSampler {
    pub fn new() -> Result<Self> {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .context("reading the machine's load")?;
        Ok(Self { system })
    }

    pub fn sample(&mut self) -> MachineLoad {
        self.system.refresh_cpu_usage();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let total = self.system.total_memory();
        MachineLoad {
            memory_used: match total {
                0 => 0.0,
                total => self.system.used_memory() as f64 / total as f64,
            },
            cpu_busy: f64::from(self.system.global_cpu_usage()) / 100.0,
        }
    }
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

/// How long the calling thread has run on a CPU since it started: what it
/// waited for and the time the OS gave other threads are left out.
#[cfg(unix)]
#[expect(
    unsafe_code,
    reason = "the thread's CPU clock is read through FFI only"
)]
pub fn thread_cpu_time() -> Result<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid, writable `timespec`.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) } != 0;
    if failed {
        return Err(std::io::Error::last_os_error()).context("reading this thread's CPU time");
    }
    Ok(Duration::new(
        u64::try_from(time.tv_sec).internal_context("a CPU time is never negative")?,
        u32::try_from(time.tv_nsec).internal_context("nanoseconds under a second fit a u32")?,
    ))
}

/// How long the calling thread has run on a CPU since it started: what it
/// waited for and the time the OS gave other threads are left out. It moves
/// in clock ticks, about 15.6 ms.
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows reports a thread's times through FFI only"
)]
pub fn thread_cpu_time() -> Result<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the current thread's pseudo-handle, and four valid, writable
    // `FILETIME`s.
    let succeeded = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } != 0;
    if !succeeded {
        return Err(std::io::Error::last_os_error()).context("reading this thread's CPU time");
    }
    // Counted in hundreds of nanoseconds.
    let hundreds_of_nanoseconds =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Ok(Duration::from_nanos(
        (hundreds_of_nanoseconds(kernel) + hundreds_of_nanoseconds(user)) * 100,
    ))
}

#[cfg(not(any(unix, windows)))]
pub fn thread_cpu_time() -> Result<Duration> {
    Err(utils::unsupported_error!(
        "reading a thread's CPU time is not supported on this platform"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_thread_s_cpu_time_counts_its_work_not_its_sleep() {
        let before_sleep = thread_cpu_time().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let slept = thread_cpu_time().unwrap() - before_sleep;
        assert!(slept < Duration::from_millis(50), "{slept:?}");

        let before_work = thread_cpu_time().unwrap();
        let started = Instant::now();
        let mut sum = 0_u64;
        while started.elapsed() < Duration::from_millis(200) {
            sum = std::hint::black_box(sum.wrapping_add(1));
        }
        let worked = thread_cpu_time().unwrap() - before_work;
        // Lenient: the OS may give some of those 200 ms to other threads.
        assert!(worked > Duration::from_millis(50), "{worked:?}");
    }
}
