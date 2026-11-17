// See `66-Video Playback Node.md`

use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Plays back a video file, decoding frames sequentially with looping. The
/// playback time (seconds) flows in through the `time_in_seconds` pin - wire a `Time`
/// variable through an `DtnConvertTimeToFloat`. See `66-Video Playback Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpVideoPlayer)]
pub struct DtnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    pub time_in_seconds: InputPin<DtyNumber>,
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
