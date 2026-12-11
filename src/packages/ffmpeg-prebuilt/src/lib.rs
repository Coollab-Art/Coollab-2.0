//! The FFmpeg we build (`build-ffmpeg.yml`), for every platform: no Rust API.
//! `FFMPEG_DIR` (`src/.cargo/config.toml`) points `ffmpeg-sys-the-third` at
//! its headers and libraries, and its `build.rs` puts the target's libraries
//! beside what links them. See `README.md` next to this file.
