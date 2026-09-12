//! Workspace task runner. Either runs one of the repo's own tasks, or - for
//! anything it doesn't recognise - sets `FFMPEG_DIR` per target OS and forwards
//! to cargo. Run via `cargo xtask <task-or-cargo-subcommand> [args...]`, e.g.
//! `cargo xtask build -p tests` or `cargo xtask preview --shader foo.fs ...`.
//!
//! Why the forwarding exists: cargo's `[env]` in `.cargo/config.toml` is
//! global - there's no way to set environment variables conditionally based on
//! the build target. `ffmpeg-sys-the-third` requires `FFMPEG_DIR` set (to use
//! bundled headers and import libs) on Windows but unset (to fall through to
//! pkg-config) on Linux/macOS. xtask handles that selection.
//!
//! Tasks stay *dispatched* rather than linked: xtask has no dependencies, and it
//! is the thing you run to build, so pulling the render stack into it would slow
//! down every `cargo xtask build`.
//!
//! `cargo build` remains the default for invoking *cargo* locally
//! (`75-xtask Demoted to CI Only.md`); tasks are for what cargo has no verb for.
//! See `169-Effect Previews.md`.

use std::path::PathBuf;
use std::process::{Command, ExitCode};

/// The repo's own tasks: a name, the crate that implements it, and the feature
/// that crate gates its binary behind.
const TASKS: &[(&str, &str, &str)] = &[("preview", "effect-preview", "cli")];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((first, rest)) = args.split_first() else {
        eprintln!("Usage: cargo xtask <task-or-cargo-subcommand> [args...]");
        eprintln!("Example: cargo xtask build -p tests");
        eprintln!(
            "Tasks: {}",
            TASKS
                .iter()
                .map(|(name, _, _)| *name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        return ExitCode::from(2);
    };

    let cargo_args = match TASKS.iter().find(|(name, _, _)| name == first) {
        // `--` so everything after it reaches the task rather than cargo.
        Some((_, crate_name, feature)) => {
            let mut cargo_args = vec![
                "run".to_owned(),
                "-p".to_owned(),
                (*crate_name).to_owned(),
                "--features".to_owned(),
                (*feature).to_owned(),
                "--".to_owned(),
            ];
            cargo_args.extend(rest.iter().cloned());
            cargo_args
        }
        None => args.clone(),
    };

    let mut cmd = Command::new("cargo");
    cmd.args(&cargo_args);

    if target_is_windows(&cargo_args) {
        cmd.env("FFMPEG_DIR", ffmpeg_prebuilt_dir());
    } else {
        cmd.env_remove("FFMPEG_DIR");
    }

    match cmd.status() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8),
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
