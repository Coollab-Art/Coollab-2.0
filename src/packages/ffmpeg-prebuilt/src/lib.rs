//! The FFmpeg we build (`build-ffmpeg.yml`), fetched for the machine it builds on by `update.py`.
//! `FFMPEG_DIR` (`src/.cargo/config.toml`) points `ffmpeg-sys-the-third` at its headers and
//! libraries, and its `build.rs` puts the libraries beside what links them. Its one function is
//! for the build script of a binary that decodes media, to find them there. See `README.md` next to
//! this file.

/// From a build script: gives the package's binaries the rpath they find FFmpeg's libraries by -
/// their own folder, where this crate's `build.rs` copies them (`target/<profile>/`), then each
/// folder `extra_folders_by_os` names for the target OS (`("linux", "../lib/coollab")`),
/// relative to the executable. Nothing on Windows, whose loader looks beside the executable on
/// its own, and only there.
///
/// A `rustc-link-arg` reaches only its own package's binaries, so each package with a binary
/// decoding media calls this.
#[expect(
    clippy::print_stdout,
    reason = "cargo reads a build script's instructions from its stdout"
)]
pub fn link_beside_the_executable(extra_folders_by_os: &[(&str, &str)]) {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let executable_folder = match target_os.as_str() {
        "linux" => "$ORIGIN",
        "macos" => "@executable_path",
        _ => return,
    };
    let extra_folders = extra_folders_by_os
        .iter()
        .filter(|(os, _)| *os == target_os)
        .map(|(_, folder)| format!("{executable_folder}/{folder}"));
    for rpath in std::iter::once(executable_folder.to_owned()).chain(extra_folders) {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{rpath}");
    }
}
