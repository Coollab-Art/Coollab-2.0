use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    check_ffmpeg_available();
    copy_ffmpeg_dlls();
}

/// Fails the build with a friendly, project-specific error if the host can't
/// find FFmpeg headers/libs. Catches two common mistakes: forgetting xtask on
/// Windows (`FFMPEG_DIR` unset), and missing system FFmpeg on Linux/macOS.
fn check_ffmpeg_available() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Empty string is treated as unset: ffmpeg-sys-the-third sees Ok("") and breaks.
    let ffmpeg_dir_set = std::env::var("FFMPEG_DIR")
        .map(|value| !value.is_empty())
        .unwrap_or(false);

    match target_os.as_str() {
        "windows" => {
            if !ffmpeg_dir_set {
                fail_windows_ffmpeg_dir_missing();
            }
        }
        "linux" | "macos" => {
            // User-managed case (e.g. cross-compile with hand-sourced prebuilt): trust them.
            if ffmpeg_dir_set {
                return;
            }
            check_pkg_config_and_ffmpeg(&target_os);
        }
        // Other targets (wasi, android, ...): no opinion, trust the build chain.
        _ => {}
    }
}

fn check_pkg_config_and_ffmpeg(target_os: &str) {
    let pkg_config_ok = Command::new("pkg-config")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pkg_config_ok {
        fail_pkg_config_missing(target_os);
    }

    let libavformat_ok = Command::new("pkg-config")
        .args(["--exists", "libavformat"])
        .status()
        .is_ok_and(|status| status.success());
    if !libavformat_ok {
        fail_ffmpeg_libs_missing(target_os);
    }
}

fn fail_windows_ffmpeg_dir_missing() -> ! {
    let prebuilt_dir = env!("CARGO_MANIFEST_DIR");
    let Colors { blue, reset, .. } = colors();
    fail_with(
        "FFMPEG_DIR is not set",
        &format!(
            r"
`ffmpeg-sys-the-third` needs FFMPEG_DIR on Windows to find the bundled
prebuilt FFmpeg, so the build would otherwise fail with a cryptic linker
error (LNK1104: cannot open file 'avformat.lib').

{blue}Pick one of these:{reset}

  (1) Use the xtask wrapper, which sets FFMPEG_DIR for you. Examples:
        cargo xtask run -p tests
        cargo xtask build -p editor

  (2) One-time setup: set FFMPEG_DIR permanently as a user env var.
      In PowerShell, run once:
        [Environment]::SetEnvironmentVariable('FFMPEG_DIR', '{prebuilt_dir}', 'User')
      Restart your terminal/IDE. Plain `cargo` commands and rust-analyzer
      will then both work without xtask.

See CLAUDE.md and Post-Mortems/68-xtask Build Wrapper.md for details."
        ),
    );
}

fn fail_pkg_config_missing(target_os: &str) -> ! {
    let install_hint = if target_os == "macos" {
        "brew install pkg-config"
    } else {
        "sudo apt install pkg-config   # Debian/Ubuntu\n  sudo dnf install pkgconf-pkg-config   # Fedora\n  sudo pacman -S pkgconf   # Arch"
    };
    let Colors { blue, reset, .. } = colors();
    fail_with(
        "pkg-config is not installed",
        &format!(
            r"
`ffmpeg-sys-the-third` uses pkg-config to locate FFmpeg headers and
libraries on {target_os}.

{blue}Install:{reset}
  {install_hint}

See CLAUDE.md and Post-Mortems/68-xtask Build Wrapper.md for details."
        ),
    );
}

fn fail_ffmpeg_libs_missing(target_os: &str) -> ! {
    let install_hint = if target_os == "macos" {
        "brew install ffmpeg"
    } else {
        "sudo apt install libavformat-dev libavfilter-dev libavcodec-dev libavdevice-dev libavutil-dev libswscale-dev libswresample-dev"
    };
    let Colors { blue, reset, .. } = colors();
    fail_with(
        "FFmpeg dev libraries not found",
        &format!(
            r"
pkg-config can't find libavformat, so `ffmpeg-sys-the-third` will fail to
link on {target_os}.

{blue}Install:{reset}
  {install_hint}

See CLAUDE.md and Post-Mortems/68-xtask Build Wrapper.md for details."
        ),
    );
}

fn fail_with(title: &str, body: &str) -> ! {
    // The sibling `ffmpeg-sys-the-third` build script runs in parallel and will
    // also fail (verbosely). Sleep briefly so cargo prints its block first, then
    // ours appears directly above the cargo exit line - the first thing the dev
    // sees reading bottom-up from the prompt.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let bar = "=".repeat(78);
    let Colors { red, reset, .. } = colors();
    eprintln!("\n{red}{bar}\nffmpeg-prebuilt: {title}\n{bar}{reset}{body}\n{red}{bar}{reset}\n");
    std::process::exit(1);
}

struct Colors {
    red: &'static str,
    blue: &'static str,
    reset: &'static str,
}

fn colors() -> Colors {
    if use_color() {
        Colors {
            red: "\x1b[1;31m",
            blue: "\x1b[1;34m",
            reset: "\x1b[0m",
        }
    } else {
        Colors {
            red: "",
            blue: "",
            reset: "",
        }
    }
}

fn use_color() -> bool {
    // NO_COLOR: any non-empty value disables color (https://no-color.org).
    if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    !matches!(std::env::var("CARGO_TERM_COLOR").as_deref(), Ok("never"))
}

/// Copies every `.dll` in `bin/` next to the built executable so they're found at runtime.
/// The list is discovered dynamically; whichever DLLs are present in `bin/` are shipped.
fn copy_ffmpeg_dlls() {
    let ffmpeg_bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin");
    let out_dir = std::env::var("OUT_DIR").unwrap();
    // OUT_DIR is something like target/debug/build/ffmpeg-prebuilt-xxxxx/out
    // The executable lands in target/debug/, so go up 3 levels.
    let target_dir = Path::new(&out_dir)
        .ancestors()
        .nth(3)
        .expect("Failed to find target directory from OUT_DIR");

    for src in dlls_in(&ffmpeg_bin) {
        let dst = target_dir.join(src.file_name().expect("dll path has a file name"));
        if !dst.exists() || file_modified(&src) > file_modified(&dst) {
            std::fs::copy(&src, &dst)
                .unwrap_or_else(|e| panic!("Failed to copy {}: {e}", src.display()));
        }
    }

    // Re-run if the FFmpeg bin directory changes
    println!("cargo:rerun-if-changed={}", ffmpeg_bin.display());
}

fn dlls_in(directory: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", directory.display()));
    entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
        })
        .collect()
}

fn file_modified(path: &Path) -> std::time::SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}
