//! Decoding media files through FFmpeg (`ffmpeg-prebuilt`): a video's frames, for the runtime's
//! video player, and an audio file's samples, resampled to one rate and laid on the audio role's
//! channels, streamed from a seek (`AudioDecoder`) or decoded whole (`DecodedAudio`). Native only:
//! FFmpeg doesn't build for a browser.

// Never panic, even on programming errors (`guidelines/GENERAL.md`): an index
// out of range is one more panic to refuse. Test code is exempt (`clippy.toml`).
#![warn(clippy::indexing_slicing)]

// Depended on for its build script, which puts FFmpeg's libraries beside what links them.
use ffmpeg_prebuilt as _;

mod audio;
mod video;

pub use audio::{AudioChunk, AudioDecoder, DECODED_SAMPLE_RATE_IN_HERTZ, DecodedAudio};
pub use video::{DecodedFrame, VideoDecoder};

use std::sync::OnceLock;
use utils::{Error, Result};

/// EAGAIN errno value - decoder needs more input data before it can produce a frame.
/// Error::Other { errno } stores the *positive* POSIX code (AVUNERROR unwraps the sign),
/// so we match against the raw EAGAIN, not AVERROR(EAGAIN).
const EAGAIN_ERRNO: i32 = libc::EAGAIN;

fn ensure_ffmpeg_initialized() -> Result<()> {
    static FFMPEG_INIT: OnceLock<Result<()>> = OnceLock::new();
    FFMPEG_INIT
        .get_or_init(|| {
            ffmpeg::init().map_err(|error| {
                Error::from(error)
                    .context("Failed to initialize FFmpeg")
                    .fix("reinstall the application: its FFmpeg libraries may be damaged")
            })
        })
        .clone()
}

/// The demuxers of the FFmpeg we build: it enables them one by one (`build-ffmpeg.sh`), so a
/// file whose demuxer is missing is one we never open. Each with the extensions it claims.
pub fn demuxers() -> Vec<(String, Vec<String>)> {
    ffmpeg::format::format::list_demuxers()
        .map(|demuxer| {
            let extensions = demuxer
                .extensions()
                .into_iter()
                .map(str::to_owned)
                .collect();
            (demuxer.name().to_owned(), extensions)
        })
        .collect()
}
