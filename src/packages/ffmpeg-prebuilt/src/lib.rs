//! The FFmpeg we build (`build-ffmpeg.yml`), fetched for the machine it builds on by `update.py`:
//! no Rust API. `FFMPEG_DIR` (`src/.cargo/config.toml`) points `ffmpeg-sys-the-third` at its
//! headers and libraries, and its `build.rs` puts them beside what links them. See `README.md`
//! next to this file.
