//! Gives the test runner the rpath it finds FFmpeg's libraries by (`ffmpeg-prebuilt` copies them
//! beside it, into `target/<profile>/`), so `./target/debug/tests` runs as CI runs it, not only
//! through `cargo run`, which puts them on the library path itself. Windows looks beside the
//! executable on its own.

fn main() {
    // Else any file of the package would run it again.
    println!("cargo:rerun-if-changed=build.rs");
    let rpath = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => "$ORIGIN",
        Ok("macos") => "@executable_path",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{rpath}");
}
