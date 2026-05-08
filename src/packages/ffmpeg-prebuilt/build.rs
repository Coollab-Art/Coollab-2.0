use std::path::{Path, PathBuf};

fn main() {
    copy_ffmpeg_dlls();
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
