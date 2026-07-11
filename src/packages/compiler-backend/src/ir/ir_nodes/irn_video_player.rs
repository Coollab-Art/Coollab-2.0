// See `66-Video Playback Node.md`

use crate::ir::{impl_ir_node, InputPin, InputPinView, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Plays back a video file, decoding frames sequentially with looping. The
/// playback time (seconds) flows in through the `time` pin - wire a `Time`
/// variable through an `IrnConvertTimeToFloat`. See `66-Video Playback Node.md`.
#[derive(Debug, Clone)]
pub struct IrnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    pub input_pins: VideoPlayerPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct VideoPlayerPins {
    pub time: InputPin<dtype::Float>,
}

impl IrnVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            label: None,
            path,
            input_pins: VideoPlayerPins::default(),
        }
    }
}

impl IrNodeView for IrnVideoPlayer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnVideoPlayer => Image, VideoPlayer);
