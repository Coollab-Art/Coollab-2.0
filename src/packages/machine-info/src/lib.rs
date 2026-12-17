//! What the machine we run on is - its OS, its CPU, its RAM - whether it may
//! be throttling, how loaded it is and how much of that is this process's,
//! how much memory this process holds and how long it and a thread of it ran:
//! for a log's header, a bug or performance report, a benchmark's record,
//! telling a frame that worked from one that waited, and a freeze of ours
//! from the machine's.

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

/// How loaded the whole machine is, and how much of it is this process's. Each
/// part is a fraction of the machine's capacity, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MachineLoad {
    /// Of its RAM, in use by every app.
    pub memory_used: f64,
    /// Of its RAM, held by this process.
    pub memory_used_by_us: f64,
    /// Of its CPUs' time, all cores together, spent busy by every app.
    pub cpu_busy: f64,
    /// Of its CPUs' time, spent running this process.
    pub cpu_busy_by_us: f64,
}

/// What other apps nearly filled, stalling every app's threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bottleneck {
    /// The RAM, so the OS pages memory out and back in.
    Memory,
    /// The CPUs.
    Cpu,
}

impl MachineLoad {
    /// What other apps filled, if anything: past 90% of it in use, and most of
    /// that not ours - this process filling the machine is its own doing.
    pub fn bottleneck(&self) -> Option<Bottleneck> {
        let is_full_of_others = |used: f64, used_by_us: f64| used >= 0.9 && used_by_us < used / 2.0;
        if is_full_of_others(self.memory_used, self.memory_used_by_us) {
            Some(Bottleneck::Memory)
        } else if is_full_of_others(self.cpu_busy, self.cpu_busy_by_us) {
            Some(Bottleneck::Cpu)
        } else {
            None
        }
    }

    /// Each part the heavier of the two: a load neither may have had at once.
    pub fn heavier_of_each(self, other: Self) -> Self {
        Self {
            memory_used: self.memory_used.max(other.memory_used),
            memory_used_by_us: self.memory_used_by_us.max(other.memory_used_by_us),
            cpu_busy: self.cpu_busy.max(other.cpu_busy),
            cpu_busy_by_us: self.cpu_busy_by_us.max(other.cpu_busy_by_us),
        }
    }
}

/// Measures the machine's load. Building one lists every CPU, so keep one and
/// sample it again and again: each sample's CPU parts cover the time since
/// the one before.
pub struct MachineLoadSampler {
    system: System,
    /// When the last sample was taken, and this process's CPU time then.
    last: (std::time::Instant, Duration),
}

impl MachineLoadSampler {
    pub fn new() -> Result<Self> {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .context("reading the machine's load")?;
        Ok(Self {
            system,
            last: (std::time::Instant::now(), process_cpu_time()?),
        })
    }

    pub fn sample(&mut self) -> Result<MachineLoad> {
        self.system.refresh_cpu_usage();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let total_memory = match self.system.total_memory() {
            0 => return Err(utils::internal_error!("the OS says the machine has no RAM")),
            total => total as f64,
        };
        let (now, our_cpu_time) = (std::time::Instant::now(), process_cpu_time()?);
        let (last_at, our_last_cpu_time) = std::mem::replace(&mut self.last, (now, our_cpu_time));
        let capacity = now.duration_since(last_at).as_secs_f64() * self.system.cpus().len() as f64;
        Ok(MachineLoad {
            memory_used: self.system.used_memory() as f64 / total_memory,
            memory_used_by_us: process_resident_bytes()? as f64 / total_memory,
            cpu_busy: f64::from(self.system.global_cpu_usage()) / 100.0,
            cpu_busy_by_us: if capacity > 0.0 {
                our_cpu_time.saturating_sub(our_last_cpu_time).as_secs_f64() / capacity
            } else {
                0.0
            },
        })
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
    Ok(kernel_plus_user(kernel, user))
}

/// A thread's or a process's CPU time, as Windows counts it: in hundreds of
/// nanoseconds, in kernel and in user mode.
#[cfg(windows)]
fn kernel_plus_user(
    kernel: windows_sys::Win32::Foundation::FILETIME,
    user: windows_sys::Win32::Foundation::FILETIME,
) -> Duration {
    let hundreds_of_nanoseconds = |time: windows_sys::Win32::Foundation::FILETIME| {
        (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
    };
    Duration::from_nanos((hundreds_of_nanoseconds(kernel) + hundreds_of_nanoseconds(user)) * 100)
}

/// How long all of this process's threads have run on a CPU since it
/// started.
#[cfg(unix)]
#[expect(
    unsafe_code,
    reason = "the process's CPU times are read through FFI only"
)]
pub fn process_cpu_time() -> Result<Duration> {
    // SAFETY: an all-zero `rusage` is a valid value, overwritten below.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `usage` is a valid, writable `rusage`.
    let failed = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0;
    if failed {
        return Err(std::io::Error::last_os_error()).context("reading this process's CPU time");
    }
    let of = |time: libc::timeval| -> Result<Duration> {
        Ok(Duration::new(
            u64::try_from(time.tv_sec).internal_context("a CPU time is never negative")?,
            u32::try_from(time.tv_usec * 1000)
                .internal_context("nanoseconds under a second fit a u32")?,
        ))
    };
    Ok(of(usage.ru_utime)? + of(usage.ru_stime)?)
}

/// How long all of this process's threads have run on a CPU since it
/// started. It moves in clock ticks, about 15.6 ms.
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows reports a process's times through FFI only"
)]
pub fn process_cpu_time() -> Result<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the current process's pseudo-handle, and four valid, writable
    // `FILETIME`s.
    let succeeded = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } != 0;
    if !succeeded {
        return Err(std::io::Error::last_os_error()).context("reading this process's CPU time");
    }
    Ok(kernel_plus_user(kernel, user))
}

#[cfg(not(any(unix, windows)))]
pub fn process_cpu_time() -> Result<Duration> {
    Err(utils::unsupported_error!(
        "reading a process's CPU time is not supported on this platform"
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

    /// A machine full of other apps is the bottleneck; one full of us is not.
    #[test]
    fn the_bottleneck_is_what_other_apps_filled() {
        let load = |memory_used, memory_used_by_us, cpu_busy, cpu_busy_by_us| MachineLoad {
            memory_used,
            memory_used_by_us,
            cpu_busy,
            cpu_busy_by_us,
        };
        assert_eq!(
            load(0.95, 0.1, 0.2, 0.1).bottleneck(),
            Some(Bottleneck::Memory)
        );
        assert_eq!(
            load(0.5, 0.1, 0.95, 0.1).bottleneck(),
            Some(Bottleneck::Cpu)
        );
        assert_eq!(load(0.95, 0.7, 0.95, 0.8).bottleneck(), None);
        assert_eq!(load(0.8, 0.1, 0.8, 0.1).bottleneck(), None);
    }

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
