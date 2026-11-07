// See `66-Video Playback Node.md`

// Behind the `video` feature, and native only: FFmpeg doesn't build for a
// browser. Elsewhere loading the op fails instead (`video_player_unsupported`).
// TODO(Video) a browser backend (`HTMLVideoElement` or WebCodecs) once the
// decoder has had its dedicated pass - see [[Video Playback]].
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod ffmpeg;

use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpVideoPlayerDesc {
    pub label: Option<String>,
    pub path: PathBuf,
    /// Playback time in seconds (fed by a `Time` source).
    pub time: InputPin<DtyFloat>,
}

impl OpVideoPlayerDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.time.from]
    }
}

pub type OpVideoPlayer = OpVideoPlayerDesc;

/// Why a video player cannot run in this build, if it cannot: checked when a
/// module is loaded, so it fails at instantiation rather than mid-show.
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
impl Operation for OpVideoPlayerDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("VideoPlayer")
    }

    fn execute(&self, _ctx: &mut GpuContext) -> Result<Vec<Data>> {
        Err(video_player_unsupported().unwrap_or_else(|| internal_error!("video playback is supported")))
    }
}
