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
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        let _ = writeln!(
            out,
            "os: {} {} (kernel {}), {}",
            System::name().unwrap_or_else(|_| std::env::consts::OS.to_owned()),
            System::os_version().unwrap_or_default(),
            System::kernel_version().unwrap_or_default(),
            std::env::consts::ARCH
        );
        let _ = writeln!(
            out,
            "cpu: {}, {} cores",
            match &system {
                Ok(system) => system
                    .cpus()
                    .first()
                    .map(|cpu| cpu.brand().trim().to_owned())
                    .unwrap_or_else(|| "unknown".to_owned()),
                Err(error) => format!("unknown ({error})"),
            },
            std::thread::available_parallelism()
                .map(|cores| cores.get())
                .unwrap_or(0)
        );
        let _ = match &system {
            Ok(system) => writeln!(
                out,
                "ram: {:.1} GB",
                system.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0)
            ),
            Err(error) => writeln!(out, "ram: unknown ({error})"),
        };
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
