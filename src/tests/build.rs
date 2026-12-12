//! Gives the test runner the rpath it finds FFmpeg's libraries by (`ffmpeg-prebuilt` copies them
//! beside it, into `target/<profile>/`), so `./target/debug/tests` runs as CI runs it, not only
//! through `cargo run`, which puts them on the library path itself.

fn main() {
    // Else any file of the package would run it again.
    println!("cargo:rerun-if-changed=build.rs");
    ffmpeg_prebuilt::link_beside_the_executable(&[]);
}
