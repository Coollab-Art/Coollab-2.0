// See `66-Video Playback Node.md`

use crate::ir::{image_output, ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Plays back a video file, decoding frames sequentially with looping. The
/// playback time (seconds) flows in through the `time` pin - wire a `Time`
/// source (`IrnTime`). See `66-Video Playback Node.md`.
#[derive(Debug, Clone)]
pub struct IrnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    pub time: IrInputPin<data_type::Float>,
}

impl IrnVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            label: None,
            path,
            time: IrInputPin::new("time"),
        }
    }
}

impl IrNodeView for IrnVideoPlayer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(time);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
