//! Stamps the build with the git commit, which an external driver checks to
//! see whether it is talking to the binary it just compiled. It reaches the
//! code through `env!` - see `commands::process::Status`.
//!
//! *When* the binary was built is deliberately not stamped here: emitting any
//! `rerun-if-changed` replaces cargo's default of re-running on every source
//! change, so a timestamp baked in here would only move when the branch does.
//! `build_identity` reads the executable's own modification time instead.
//!
//! It gives the executable the rpath it finds FFmpeg's libraries by. On
//! Windows it also embeds the icon, the manifest (DPI awareness, long
//! paths, Common Controls v6) and the version info into the executable.

use std::process::Command;

fn main() {
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=COOLLAB_GIT_COMMIT={commit}");

    // `HEAD` holds only `ref: refs/heads/<branch>`, which a commit does not
    // touch: the commit moves the branch's ref (or `packed-refs`, once git
    // has packed it). Watching `HEAD` alone kept reporting the commit of the
    // last branch switch. `--git-path` also finds them in a worktree.
    for path in ["HEAD", "packed-refs"] {
        watch_git_path(path);
    }
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch_git_path(&branch);
    }

    find_ffmpeg_beside_the_executable();

    #[cfg(windows)]
    embed_windows_resources();
}

/// Where the executable finds FFmpeg's libraries (`ffmpeg-prebuilt`): beside
/// it, as in `target/<profile>/`, and where a release puts them - Windows
/// looks beside the executable on its own.
fn find_ffmpeg_beside_the_executable() {
    let rpaths: &[&str] = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => &["$ORIGIN", "$ORIGIN/../lib/coollab"],
        Ok("macos") => &["@executable_path", "@executable_path/../Frameworks"],
        _ => &[],
    };
    for rpath in rpaths {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{rpath}");
    }
}

#[cfg(windows)]
#[expect(clippy::panic, reason = "a build script reports failure by panicking")]
fn embed_windows_resources() {
    println!("cargo:rerun-if-changed=app-resources/icons/Coollab.ico");
    println!("cargo:rerun-if-changed=app-resources/Coollab.manifest");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("app-resources/icons/Coollab.ico")
        .set_manifest_file("app-resources/Coollab.manifest")
        .set("ProductName", "Coollab")
        .set("FileDescription", "Coollab")
        .set("OriginalFilename", "Coollab.exe");
    if let Err(error) = resource.compile() {
        panic!("could not embed the Windows resources: {error}");
    }
}

fn watch_git_path(path: &str) {
    if let Some(file) = git(&["rev-parse", "--git-path", path]) {
        println!("cargo:rerun-if-changed={file}");
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "a build script, run by cargo: no window to open a console over"
)]
fn git(arguments: &[&str]) -> Option<String> {
    Command::new("git")
        .args(arguments)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|output| output.trim().to_owned())
}
