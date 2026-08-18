// HACK(Compiler) The other half of `src/.cargo/assimp-draco-toolchain.cmake`.
//
// That toolchain file makes assimp *compile* Draco, but `asset-importer-sys` doesn't know
// Draco exists, so it only ever emits `-l assimp` and the draco:: symbols end up
// unresolved. Nothing else can emit this: the link directive has to come from a crate that
// depends on asset-importer-sys, so that Cargo orders `-l draco` after `-l assimp` (GNU ld
// resolves a static archive only against what precedes it).
//
// The search path is already on the link line - asset-importer-sys emits its OUT_DIR/lib,
// which is where cmake installs draco too. The library name is `draco` on every platform
// because the toolchain file sets `ASSIMP_BUILD_DRACO_STATIC`, whose target carries
// `OUTPUT_NAME draco`.
//
// TODO(Compiler) Delete this file when the toolchain file goes - both halves go away
// together once `asset-importer-sys` grows a `draco` cargo feature.
//
// See `153-Assimp Build.md`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-link-lib=static=draco");
}
