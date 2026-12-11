// See `66-Video Playback Node.md`

use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole, ProducedEncoding, Stored};

/// The frame of the video file at `path` showing at `current_time`, as
/// `ending` says outside its duration. Every frame is converted to 8-bit
/// sRGB, whatever the file holds. See `66-Video Playback Node.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpVideoPlayer)]
pub struct HirVideoPlayer {
    pub label: Option<String>,
    /// See `HirLoadFile::content_hash`.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[hir_node(cpu_value_encodings)]
    pub current_time: InputPin<DtyTimePoint>,
    pub ending: InputPin<DtyVideoEnding>,
}

impl HirVideoPlayer {
    pub fn new() -> Self {
        Self::default()
    }

    fn produces(&self) -> ProducedEncoding {
        ProducedEncoding::stored(Stored::SRGB_U8_STRAIGHT)
    }
}

impl_ir_node!(boxed HirVideoPlayer => DtyColorImage, VideoPlayer, produces Self::produces);
