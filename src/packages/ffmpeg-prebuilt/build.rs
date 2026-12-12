#![expect(
    clippy::panic,
    clippy::expect_used,
    reason = "a build script fails the build, saying why, by panicking"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Puts the target platform's FFmpeg libraries in the target directory, under
/// the names its loader asks for, so what links them runs from there - and
/// tells cargo, which then adds the folder to the library path of what it runs
/// (`cargo run`, `cargo test`, whose binaries sit in `deps/`).
fn main() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let library_dir = crate_dir.join("lib");
    println!("cargo:rerun-if-changed={}", library_dir.display());
    println!("cargo:rerun-if-changed={}", crate_dir.join("release.json").display());
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    verify_fetched(crate_dir);
    if std::env::var_os("FFMPEG_DIR").is_none_or(|value| value.is_empty()) {
        // Without it, `ffmpeg-sys-the-third` looks for a system FFmpeg, and fails
        // to link, or links another version than our headers'.
        panic!(
            "FFMPEG_DIR is not set: `src/.cargo/config.toml` sets it, which cargo only reads when run from `src/` or below"
        );
    }

    let out_dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    // OUT_DIR lies under `target/<profile>/build/`, how deep depending on the
    // cargo version; the executables are in `target/<profile>/`.
    let target_dir = Path::new(&out_dir)
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR lies under the profile's `build` folder");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    for (library, loaded_as) in libraries_to_load(&library_dir, &target_os) {
        let destination = target_dir.join(loaded_as);
        if !destination.exists() || modified(&library) > modified(&destination) {
            std::fs::copy(&library, &destination).unwrap_or_else(|error| {
                panic!(
                    "copying {} to {}: {error}",
                    library.display(),
                    destination.display()
                )
            });
        }
    }
    println!("cargo:rustc-link-search=native={}", target_dir.display());
}

/// Fails the build, saying how to fix it, when the release `release.json` pins is not the one
/// `update.py` last fetched: none fetched yet, or one pinned since.
fn verify_fetched(crate_dir: &Path) {
    const FIX: &str = "run `python src/packages/ffmpeg-prebuilt/update.py` from the repository root";
    let pinned = std::fs::read_to_string(crate_dir.join("release.json"))
        .unwrap_or_else(|error| panic!("reading release.json: {error}"));
    let tag = pinned
        .split("\"tag\"")
        .nth(1)
        .and_then(|after| after.split('"').nth(1))
        .expect("release.json names its tag");
    match std::fs::read_to_string(crate_dir.join("lib").join("FETCHED_RELEASE.txt")) {
        Ok(fetched) if fetched.trim() == tag => {}
        Ok(fetched) => panic!(
            "FFmpeg {} is fetched, but {tag} is pinned: {FIX}",
            fetched.trim()
        ),
        Err(_) => panic!("FFmpeg is not fetched yet: {FIX}"),
    }
}

/// The libraries of `target_os` in `library_dir`, each with the file name its
/// loader looks for.
fn libraries_to_load(library_dir: &Path, target_os: &str) -> Vec<(PathBuf, String)> {
    let entries = std::fs::read_dir(library_dir)
        .unwrap_or_else(|error| panic!("reading {}: {error}", library_dir.display()));
    let mut libraries = Vec::new();
    for path in entries.map(|entry| entry.expect("listing FFmpeg's libraries").path()) {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        match target_os {
            "windows" if name.ends_with(".dll") => libraries.push((path, name)),
            // `libavcodec.so.63`, the SONAME; `libavcodec.so` is the linker's.
            "linux" if name.contains(".so.") => libraries.push((path, name)),
            // One file per library, loaded by its install name.
            "macos" if name.ends_with(".dylib") => {
                let loaded_as = install_name(&path);
                libraries.push((path, loaded_as));
            }
            _ => {}
        }
    }
    libraries
}

/// The file name in `dylib`'s install name (`@rpath/libavcodec.63.dylib`).
#[expect(
    clippy::disallowed_methods,
    reason = "a build script, run by cargo: no window to open a console over"
)]
fn install_name(dylib: &Path) -> String {
    let output = Command::new("otool")
        .arg("-D")
        .arg(dylib)
        .output()
        .unwrap_or_else(|error| panic!("running otool on {}: {error}", dylib.display()));
    // The file, then its install name, each on a line.
    let stdout = String::from_utf8_lossy(&output.stdout);
    let install_name = stdout
        .lines()
        .nth(1)
        .unwrap_or_else(|| panic!("{} has no install name", dylib.display()));
    install_name
        .rsplit('/')
        .next()
        .unwrap_or(install_name)
        .trim()
        .to_owned()
}

fn modified(path: &Path) -> std::time::SystemTime {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}
