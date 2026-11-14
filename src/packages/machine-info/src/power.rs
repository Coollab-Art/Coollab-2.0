//! Whether the machine may be throttling: a laptop on battery or in a
//! power-saving mode runs 20% slower or more, and two runs then differ by
//! more than any change we would measure. Kept out of a benchmark's
//! `MachineInfo`: a machine on battery is still the same machine, whose runs
//! compare (`234-Tests Benchmark.md`).

use serde::{Deserialize, Serialize};

/// `None` where it can't be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PowerState {
    pub on_battery: Option<bool>,
    /// The OS's power-saving plan or mode is on.
    pub power_saving: Option<bool>,
}

impl PowerState {
    pub fn of_this_machine() -> Self {
        Self {
            on_battery: on_battery(),
            power_saving: power_saving(),
        }
    }

    /// Why timings measured now would not compare with others, if they would
    /// not.
    pub fn throttling_reason(&self) -> Option<&'static str> {
        match (self.on_battery, self.power_saving) {
            (Some(true), _) => Some("the machine runs on battery"),
            (_, Some(true)) => Some("the OS's power-saving mode is on"),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
fn command_output(program: &str, arguments: &[&str]) -> Option<String> {
    let output = utils::command(program).args(arguments).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "Windows reports the power source through FFI only"
)]
fn on_battery() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 0,
        BatteryLifePercent: 0,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: `status` is a valid, writable SYSTEM_POWER_STATUS for the call.
    let succeeded = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    // 0 is offline, 1 online, 255 unknown.
    match (succeeded, status.ACLineStatus) {
        (true, 0) => Some(true),
        (true, 1) => Some(false),
        _ => None,
    }
}

/// Asked of the API rather than `powercfg`, which would flash a console
/// window over a GUI app, and block its start.
#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "Windows reports the power plan through FFI only"
)]
fn power_saving() -> Option<bool> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::System::Power::PowerGetActiveScheme;
    use windows_sys::core::GUID;
    // The "Power saver" plan's well-known id.
    const POWER_SAVER: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
    let mut scheme: *mut GUID = std::ptr::null_mut();
    // SAFETY: a null root key asks for the current user's plan; on success
    // `scheme` points at a GUID the call allocated, which we free below.
    let failed = unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &mut scheme) } != 0;
    if failed || scheme.is_null() {
        return None;
    }
    // SAFETY: `scheme` is the valid GUID the call returned.
    let active = unsafe { *scheme };
    // SAFETY: the call allocated `scheme` with `LocalAlloc`, freed once here.
    unsafe { LocalFree(scheme.cast()) };
    // `GUID` has no `PartialEq`.
    let fields = |guid: GUID| (guid.data1, guid.data2, guid.data3, guid.data4);
    Some(fields(active) == fields(POWER_SAVER))
}

#[cfg(target_os = "macos")]
fn on_battery() -> Option<bool> {
    command_output("pmset", &["-g", "batt"]).map(|output| output.contains("'Battery Power'"))
}

#[cfg(target_os = "macos")]
fn power_saving() -> Option<bool> {
    command_output("pmset", &["-g"]).map(|output| {
        output
            .lines()
            .any(|line| line.split_whitespace().eq(["lowpowermode", "1"]))
    })
}

#[cfg(target_os = "linux")]
fn on_battery() -> Option<bool> {
    // On battery when a mains supply exists and none is online; a desktop,
    // without one, counts as on mains.
    let supplies = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).ok();
    let mut mains_online = None;
    for supply in supplies.flatten() {
        if read(supply.path().join("type")).is_some_and(|kind| kind.trim() == "Mains") {
            let online =
                read(supply.path().join("online")).is_some_and(|online| online.trim() == "1");
            mains_online = Some(mains_online.unwrap_or(false) || online);
        }
    }
    Some(mains_online == Some(false))
}

/// The ACPI platform profile that power-profiles-daemon sets, read rather
/// than asked of its client, a script whose start would block ours.
#[cfg(target_os = "linux")]
fn power_saving() -> Option<bool> {
    let profile = std::fs::read_to_string("/sys/firmware/acpi/platform_profile").ok()?;
    Some(matches!(profile.trim(), "low-power" | "quiet"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn on_battery() -> Option<bool> {
    None
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn power_saving() -> Option<bool> {
    None
}
