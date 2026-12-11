// See `66-Video Playback Node.md`

// Behind the `video` feature, and native only: FFmpeg doesn't build for a
// browser. Elsewhere loading the op fails instead (`video_player_unsupported`).
// TODO(Video) a browser backend (`HTMLVideoElement` or WebCodecs) - see
// `Video Playback.md`.
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod ffmpeg;
#[cfg(any(test, all(feature = "video", not(target_arch = "wasm32"))))]
mod frames;
#[cfg(any(test, all(feature = "video", not(target_arch = "wasm32"))))]
mod timeline;

use crate::jobs::{Job, JobSuccession, Placeholder};
use crate::prelude::*;
use runtime_derive::EnumDataType;
use slots::EnumValueBridge;

/// The frame of the video file at `path` showing at `current_time`, decoded
/// by a job: the decoder is the call's, kept between frames, which seeks to
/// the keyframe before a frame far from the last one and decodes a few frames
/// ahead of the one shown. Its file is followed by its content hash, else by
/// its version, as `OpLoadFile`'s is.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpVideoPlayer {
    pub path: InputPin<DtyPath>,
    pub current_time: InputPin<DtyTimePoint>,
    pub ending: InputPin<DtyVideoEnding>,
    /// The hash of the file's bytes, when the compiler knows them: what keys
    /// the op, with its path, instead of its file's version.
    pub content_hash: Option<u64>,
}

/// What a video shows outside its duration: before its start, at a negative
/// time, as after its end.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, EnumValueBridge, EnumDataType)]
pub enum VideoEnding {
    /// It plays again from its start.
    #[default]
    Loop,
    /// Its first frame before its start, its last after its end.
    Hold,
    /// Nothing.
    Transparent,
}

/// The extensions of the video files `OpVideoPlayer` reads, lowercase and
/// without the dot: listed in every build, so a video is recognised as one
/// wherever it cannot be played.
pub fn video_file_extensions() -> Vec<&'static str> {
    vec![
        "mp4", "mov", "m4v", "mkv", "webm", "avi", "mpg", "mpeg", "ts", "ogv", "wmv", "flv",
    ]
}

/// Why a video player cannot run in this build, if it cannot
/// (`Traits::unsupported`).
pub(crate) fn video_player_unsupported() -> Option<Error> {
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    return None;
    #[cfg(all(not(feature = "video"), not(target_arch = "wasm32")))]
    {
        let error = utils::unsupported_error!(
            "Video playback is disabled for now - we're working on it and it will come back in a future version."
        );
        Some(if cfg!(debug_assertions) {
            error.fix("dev: rebuild with `--features video` to turn it back on")
        } else {
            error
        })
    }
    #[cfg(target_arch = "wasm32")]
    return Some(utils::unsupported_in_browser!("Video playback"));
}

impl ExecuteJob for OpVideoPlayer {
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        ffmpeg::job(self, ctx)
    }

    #[cfg(not(all(feature = "video", not(target_arch = "wasm32"))))]
    fn job(&self, _ctx: &mut GpuContext) -> Result<Job> {
        Err(video_player_unsupported().unwrap_or_else(|| {
            internal_error!("video playback is supported in this build, yet its stub ran")
        }))
    }

    /// Its key moves with every frame: a frame waits for the one before,
    /// which stands in meanwhile.
    fn succession(&self) -> JobSuccession {
        JobSuccession::OneInFlight
    }
}

impl OpTraits for OpVideoPlayer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        // A switcher's next scene opens its video and decodes its first
        // frame ahead of time.
        warmable: true,
        reads_files: true,
        placeholder_while_pending: |_| Some(Placeholder::TransparentImage),
        keying: Keying::Kind(|op| match op.content_hash {
            Some(_) => KeyKind::Pure,
            None => KeyKind::FileVersion { path: op.path.from },
        }),
        audio_input_duration: |_| None,
        unsupported: video_player_unsupported,
    };
}
