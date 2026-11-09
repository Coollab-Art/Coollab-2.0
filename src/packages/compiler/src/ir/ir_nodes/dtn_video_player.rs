// See `66-Video Playback Node.md`

use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Plays back a video file, decoding frames sequentially with looping. The
/// playback time (seconds) flows in through the `time` pin - wire a `Time`
/// variable through an `DtnConvertTimeToFloat`. See `66-Video Playback Node.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    pub time: InputPin<DtyFloat>,
}

impl DtnVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }
}

impl_ir_node!(DtnVideoPlayer => DtyImage, VideoPlayer);
