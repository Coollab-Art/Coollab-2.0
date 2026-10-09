//! Marker crate that bundles a Windows FFmpeg distribution, pulled in by
//! `runtime`'s `video` feature only. Has no Rust API:
//! its `build.rs` copies FFmpeg DLLs into `target/<profile>/` for any binary
//! that depends on this crate, and sets `FFMPEG_DIR` so `ffmpeg-sys-the-third`
//! finds the bundled headers and import libs. On Linux/macOS this crate does
//! nothing (FFmpeg is found via `pkg-config`). See `README.md` next to this
//! file and `66-Video Playback Node.md`.
