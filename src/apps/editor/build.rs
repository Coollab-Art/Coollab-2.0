//! Stamps the build with the git commit, which an external driver checks to
//! see whether it is talking to the binary it just compiled. It reaches the
//! code through `env!` - see `commands::Status`.
//!
//! *When* the binary was built is deliberately not stamped here: emitting any
//! `rerun-if-changed` replaces cargo's default of re-running on every source
//! change, so a timestamp baked in here would only move when the branch does.
//! `build_identity` reads the executable's own modification time instead.

use std::process::Command;

fn main() {
    let commit = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|commit| commit.trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=COOLLAB_GIT_COMMIT={commit}");
    println!("cargo:rerun-if-changed=../../../.git/HEAD");
}
