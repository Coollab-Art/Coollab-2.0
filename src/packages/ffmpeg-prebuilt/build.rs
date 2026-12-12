#![expect(
    clippy::panic,
    clippy::expect_used,
    reason = "a build script fails the build, saying why, by panicking"
)]

use std::path::{Path, PathBuf};

/// Puts the target platform's FFmpeg libraries in the target directory, so what
/// links them runs from there - and tells cargo, which then adds the folder to
/// the library path of what it runs (`cargo run`, `cargo test`, whose binaries sit in `deps/`).
fn main() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let library_dir = crate_dir.join("lib");
    // The libraries, and `lib/release.json`, which says which release they are.
    println!("cargo:rerun-if-changed={}", library_dir.display());
    println!(
        "cargo:rerun-if-changed={}",
        crate_dir.join("release.json").display()
    );
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    require_the_pinned_release(crate_dir);
    if std::env::var_os("FFMPEG_DIR").is_none_or(|value| value.is_empty()) {
        // Without it, `ffmpeg-sys-the-third` looks for a system FFmpeg, and fails
        // to link, or links another version than our headers'.
        panic!(
            "FFMPEG_DIR is not set: `src/.cargo/config.toml` sets it, which cargo only reads when run from `src/` or below"
        );
    }
    let target_dir = target_dir();
    copy_libraries(&library_dir, &target_dir);
    println!("cargo:rustc-link-search=native={}", target_dir.display());
}

/// Fails the build, saying how to fix it, unless the release `release.json` pins is the one
/// `update.py` last fetched, which left a copy of `release.json` in `lib/`.
fn require_the_pinned_release(crate_dir: &Path) {
    const FIX: &str =
        "run `python src/packages/ffmpeg-prebuilt/update.py` from the repository root";
    let pinned_path = crate_dir.join("release.json");
    let pinned = std::fs::read(&pinned_path)
        .unwrap_or_else(|error| panic!("reading {}: {error}", pinned_path.display()));
    match std::fs::read(crate_dir.join("lib").join("release.json")) {
        Ok(fetched) if fetched == pinned => {}
        Ok(_) => panic!("the FFmpeg fetched is not the release `release.json` pins: {FIX}"),
        Err(_) => panic!("FFmpeg is not fetched yet: {FIX}"),
    }
}

/// `target/<profile>/`, where the executables are.
fn target_dir() -> PathBuf {
    let out_dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    // OUT_DIR lies under `target/<profile>/build/`, how deep depending on the
    // cargo version.
    Path::new(&out_dir)
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR lies under the profile's `build` folder")
        .to_owned()
}

/// Copies the target OS's libraries into `target_dir`, but those whose copy there is up to date.
fn copy_libraries(library_dir: &Path, target_dir: &Path) {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    for library in libraries_to_load(library_dir, &target_os) {
        let destination = target_dir.join(library.file_name().expect("a library is a file"));
        if !destination.exists() || modified_time(&library) > modified_time(&destination) {
            std::fs::copy(&library, &destination).unwrap_or_else(|error| {
                panic!(
                    "copying {} to {}: {error}",
                    library.display(),
                    destination.display()
                )
            });
        }
    }
}

/// The libraries of `target_os` in `library_dir`, each a file named as its
/// loader asks for it: on Linux and macOS, the names the linker looks for are
/// symlinks to them.
fn libraries_to_load(library_dir: &Path, target_os: &str) -> Vec<PathBuf> {
    let extension = match target_os {
        "windows" => ".dll",
        // `libavcodec.so.63`, the SONAME.
        "linux" => ".so.",
        // `libavcodec.63.dylib`, the install name.
        "macos" => ".dylib",
        _ => return Vec::new(),
    };
    let entries = std::fs::read_dir(library_dir)
        .unwrap_or_else(|error| panic!("reading {}: {error}", library_dir.display()));
    entries
        .map(|entry| entry.expect("listing FFmpeg's libraries"))
        .filter(|entry| {
            let is_symlink = entry
                .file_type()
                .is_ok_and(|file_type| file_type.is_symlink());
            !is_symlink && entry.file_name().to_string_lossy().contains(extension)
        })
        .map(|entry| entry.path())
        .collect()
}

fn modified_time(path: &Path) -> std::time::SystemTime {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .unwrap_or_else(|error| panic!("reading when {} was modified: {error}", path.display()))
}
