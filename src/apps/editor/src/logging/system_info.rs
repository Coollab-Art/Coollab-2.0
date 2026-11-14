//! What we would otherwise ask a reporter for: the build, the machine, the
//! session. Written once at the top of the log, and into a bug report.

use crate::command::commands::process::build_identity;
use std::fmt::Write;

/// Which packaging this executable came from, as far as it can tell.
fn package_kind() -> &'static str {
    if cfg!(debug_assertions) {
        return "dev checkout";
    }
    if std::env::var_os("FLATPAK_ID").is_some() {
        return "Flatpak";
    }
    if cfg!(target_os = "macos")
        && std::env::current_exe()
            .map(|path| path.to_string_lossy().contains(".app/Contents/"))
            .unwrap_or(false)
    {
        return "macOS app";
    }
    "archive"
}

/// The whole block, one fact per line.
pub fn system_info() -> String {
    let build = build_identity(None);
    let mut out = String::new();
    let _ = writeln!(out, "Coollab {} ({})", build.version, build.git_commit);
    let _ = writeln!(
        out,
        "build: {} {}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        package_kind()
    );
    // The time zone once, rather than an offset on every line: what lines a
    // report from elsewhere up with the release history.
    let _ = writeln!(out, "time zone: UTC{}", chrono::Local::now().format("%:z"));
    {
        let or_unknown = |result: utils::Result<String>| {
            result.unwrap_or_else(|error| format!("unknown ({error})"))
        };
        let _ = writeln!(
            out,
            "os: {} (kernel {}), {}",
            or_unknown(machine_info::os_name_and_version()),
            or_unknown(machine_info::kernel_version()),
            std::env::consts::ARCH
        );
        let _ = writeln!(
            out,
            "cpu: {}, {} cores",
            or_unknown(machine_info::cpu_brand()),
            std::thread::available_parallelism()
                .map(|cores| cores.get())
                .unwrap_or(0)
        );
        let ram = machine_info::total_ram_bytes()
            .map(|bytes| format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0)));
        let _ = writeln!(out, "ram: {}", or_unknown(ram));
        let power = machine_info::PowerState::of_this_machine();
        let _ = writeln!(
            out,
            "power: {}",
            match (
                power.throttling_reason(),
                power.on_battery,
                power.power_saving
            ) {
                (Some(reason), _, _) => reason,
                (None, None, None) => "unknown",
                (None, _, _) => "not throttled, as far as the OS tells",
            }
        );
    }
    let _ = writeln!(
        out,
        "language: {}",
        sys_locale::get_locale().unwrap_or_else(|| "unknown".to_owned())
    );
    let _ = writeln!(
        out,
        "arguments: {}",
        std::env::args_os()
            .skip(1)
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    );
    out.truncate(out.trim_end().len());
    out
}
