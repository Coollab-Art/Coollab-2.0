//! Stamps the build with what an external driver needs to check it is
//! talking to the binary it just compiled: the git commit and the build
//! time. Both reach the code through `option_env!` - see `commands::Status`.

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

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    println!("cargo:rustc-env=COOLLAB_BUILD_TIMESTAMP={timestamp}");
}
