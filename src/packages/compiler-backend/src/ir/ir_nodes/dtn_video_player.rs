// See `66-Video Playback Node.md`

use crate::ir::{InputPin, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Plays back a video file, decoding frames sequentially with looping. The
/// playback time (seconds) flows in through the `time` pin - wire a `Time`
/// variable through an `DtnConvertTimeToFloat`. See `66-Video Playback Node.md`.
#[derive(Debug, Clone)]
pub struct DtnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    pub input_pins: VideoPlayerPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct VideoPlayerPins {
    pub time: InputPin<DtyFloat>,
}

impl DtnVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            label: None,
            path,
            input_pins: VideoPlayerPins::default(),
        }
    }
}

impl DataNode for DtnVideoPlayer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnVideoPlayer => Image, VideoPlayer);
