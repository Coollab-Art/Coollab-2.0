// See `66-Video Playback Node.md`

// Native only: FFmpeg doesn't build for a browser, where instantiating the op
// fails instead (see `rt_function.rs`).
// TODO(Video) a browser backend (`HTMLVideoElement` or WebCodecs) once the
// decoder has had its dedicated pass - see [[Video Playback]].
#[cfg(not(target_arch = "wasm32"))]
mod ffmpeg;

#[cfg(not(target_arch = "wasm32"))]
pub use ffmpeg::OpVideoPlayer;

use crate::prelude::*;

#[derive(Debug, Clone)]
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
