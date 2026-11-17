// See `66-Video Playback Node.md`

// Behind the `video` feature, and native only: FFmpeg doesn't build for a
// browser. Elsewhere loading the op fails instead (`video_player_unsupported`).
// TODO(Video) a browser backend (`HTMLVideoElement` or WebCodecs) once the
// decoder has had its dedicated pass - see `Video Playback.md`.
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod ffmpeg;

use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpVideoPlayer {
    pub label: Option<String>,
    // TODO(Video) a path pin, keyed by its file's version as `OpLoadFile` is
    // (`KeyKind::FileVersion`), resolved under the files root rather than the
    // working directory, and the decoder reopened when the version moves:
    // today a video changed at the same path keeps its stale decoder.
    pub path: PathBuf,
    pub time_in_seconds: InputPin<DtyNumber>,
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

#[cfg(not(all(feature = "video", not(target_arch = "wasm32"))))]
impl Execute for OpVideoPlayer {
    fn execute(&self, _ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Err(video_player_unsupported().unwrap_or_else(|| {
            internal_error!("video playback is supported in this build, yet its stub ran")
        }))
    }
}

impl OpTraits for OpVideoPlayer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: video_player_unsupported,
    };
}
