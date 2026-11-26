//! Workspace task runner. Sets `FFMPEG_DIR` per target OS, then forwards all
//! args to cargo. Run via `cargo xtask <cargo-subcommand> [args...]`, e.g.
//! `cargo xtask build -p editor --features video`. Only needed with the
//! `video` feature, the one thing that builds FFmpeg.
//!
//! Why this exists: cargo's `[env]` in `.cargo/config.toml` is global - there's
//! no way to set environment variables conditionally based on the build target.
//! `ffmpeg-sys-the-third` requires `FFMPEG_DIR` set (to use bundled headers and
//! import libs) on Windows but unset (to fall through to pkg-config) on
//! Linux/macOS. xtask handles that selection.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev-only tool: failing loudly and printing to the terminal is what it is for"
)]

use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("Usage: cargo xtask <cargo-subcommand> [args...]");
        eprintln!("Example: cargo xtask build -p tests");
        return ExitCode::from(2);
    }

    let target_is_windows = target_is_windows(&args);

    #[expect(
        clippy::disallowed_methods,
        reason = "a console tool: no window to open a console over"
    )]
    let mut cmd = Command::new("cargo");
    cmd.args(&args);

    if target_is_windows {
        cmd.env("FFMPEG_DIR", ffmpeg_prebuilt_dir());
    } else {
        cmd.env_remove("FFMPEG_DIR");
    }

    match cmd.status() {
        // A code that doesn't fit an exit code is a failure, never a 0.
        Ok(status) => ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1)),
        Err(error) => {
            eprintln!("xtask: failed to execute cargo: {error}");
            ExitCode::from(1)
        }
    }
}

fn ffmpeg_prebuilt_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR is .../src/xtask. ffmpeg-prebuilt lives at .../src/packages/ffmpeg-prebuilt.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .expect("xtask manifest dir has a parent")
        .join("packages")
        .join("ffmpeg-prebuilt")
}

fn target_is_windows(args: &[String]) -> bool {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--target" {
            if let Some(next) = iter.next() {
                return next.contains("windows");
            }
        } else if let Some(target) = arg.strip_prefix("--target=") {
            return target.contains("windows");
        }
    }
    cfg!(target_os = "windows")
}
