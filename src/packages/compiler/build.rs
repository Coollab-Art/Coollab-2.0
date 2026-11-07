#![expect(clippy::panic, reason = "a build script reports failure by panicking")]
// HACK(Compiler) The other half of `src/.cargo/assimp-draco-toolchain.cmake`.
//
// That toolchain file makes assimp *compile* Draco, but `asset-importer-sys` doesn't know
// Draco exists, so it only ever emits `-l assimp` and the draco:: symbols end up
// unresolved. Nothing else can emit this: the link directive has to come from a crate that
// depends on asset-importer-sys, so that Cargo orders `-l draco` after `-l assimp` (GNU ld
// resolves a static archive only against what precedes it).
//
// Where cmake leaves `libdraco.a` / `draco.lib` is not something to guess: it differs by
// generator (MSVC puts it under a per-profile folder) and was missing from the search path
// on Linux CI. So we look for it under asset-importer-sys's cmake output - found through
// `DEP_ASSIMP_INCLUDE`, the `<out>/include` it exports to direct dependents - and emit the
// folder it is actually in. Not finding it means cmake didn't build Draco at all, which is
// worth failing loudly over.
//
// The library is `draco` because the toolchain file sets `ASSIMP_BUILD_DRACO_STATIC`, whose
// target carries `OUTPUT_NAME draco` - plus a `d` in a debug cmake build outside MSVC
// (`dracod`), where assimp's `ASSIMP_INJECT_DEBUG_POSTFIX` suffixes every library. Missing
// that suffix is what kept Linux and macOS CI red.
//
// TODO(Compiler) Delete this file when the toolchain file goes - both halves go away
// together once `asset-importer-sys` grows a `draco` cargo feature.
//
// See `153-Assimp Build.md`.
#![allow(
    clippy::disallowed_methods,
    reason = "fires in the browser build's clippy only, but a build script runs on the build machine, never in the browser"
)]

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DEP_ASSIMP_INCLUDE");

    // assimp is native only (see Cargo.toml), so there is nothing to link in a browser build.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        return;
    }

    let Some(cmake_output) = std::env::var_os("DEP_ASSIMP_INCLUDE")
        .map(PathBuf::from)
        .and_then(|include| include.parent().map(Path::to_path_buf))
    else {
        panic!(
            "DEP_ASSIMP_INCLUDE is not set: is `asset-importer-sys` still a direct dependency of `compiler`?"
        );
    };
    // Where cmake installs it, checked first so the recursive search rarely walks the
    // whole build tree.
    let Some((draco_folder, draco_name)) = ["lib", "lib64"]
        .iter()
        .find_map(|folder| draco_in(&cmake_output.join(folder)))
        .or_else(|| find_draco(&cmake_output))
    else {
        panic!(
            "assimp's cmake build in {} produced no Draco library. Check that `src/.cargo/assimp-draco-toolchain.cmake` is still picked up (CMAKE_TOOLCHAIN_FILE in `src/.cargo/config.toml`), then `cargo clean -p asset-importer-sys` to force a fresh cmake configure.",
            cmake_output.display()
        );
    };
    println!("cargo:rustc-link-search=native={}", draco_folder.display());
    println!("cargo:rustc-link-lib=static={draco_name}");
}

/// The folder holding the Draco library and its link name, searched recursively so it
/// doesn't matter which `lib`/`lib64`/`build/lib/<profile>` cmake chose.
fn find_draco(directory: &Path) -> Option<(PathBuf, &'static str)> {
    draco_in(directory).or_else(|| {
        std::fs::read_dir(directory)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .find_map(|subfolder| find_draco(&subfolder))
    })
}

fn draco_in(directory: &Path) -> Option<(PathBuf, &'static str)> {
    ["draco", "dracod"].into_iter().find_map(|name| {
        [format!("lib{name}.a"), format!("{name}.lib")]
            .iter()
            .any(|file| directory.join(file).is_file())
            .then(|| (directory.to_path_buf(), name))
    })
}
