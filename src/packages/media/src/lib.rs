//! Decoding media files through FFmpeg (`ffmpeg-prebuilt`): a video's frames, for the runtime's
//! video player. Native only: FFmpeg doesn't build for a browser.

// Never panic, even on programming errors (`guidelines/GENERAL.md`): an index
// out of range is one more panic to refuse. Test code is exempt (`clippy.toml`).
#![warn(clippy::indexing_slicing)]

// Depended on for its build script, which puts FFmpeg's libraries beside what links them.
use ffmpeg_prebuilt as _;

mod video;

pub use video::{DecodedFrame, VideoDecoder};

use std::sync::Mutex;
use utils::{Error, Result, lock};

static FFMPEG_INIT: std::sync::Once = std::sync::Once::new();
static FFMPEG_INIT_ERROR: Mutex<Option<Error>> = Mutex::new(None);

fn ensure_ffmpeg_initialized() -> Result<()> {
    FFMPEG_INIT.call_once(|| {
        if let Err(error) = ffmpeg::init() {
            *lock(&FFMPEG_INIT_ERROR) = Some(
                Error::from(error)
                    .context("Failed to initialize FFmpeg")
                    .fix("reinstall the application: its FFmpeg libraries may be damaged"),
            );
        }
    });
    match lock(&FFMPEG_INIT_ERROR).as_ref() {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

/// The demuxers of the FFmpeg we build: it enables them one by one (`build-ffmpeg.sh`), so a
/// file whose demuxer is missing is one we never open. Each with the extensions it claims.
pub fn demuxers() -> Vec<(String, Vec<String>)> {
    ffmpeg::format::format::list_demuxers()
        .map(|demuxer| {
            let extensions = demuxer.extensions().into_iter().map(str::to_owned).collect();
            (demuxer.name().to_owned(), extensions)
        })
        .collect()
}
