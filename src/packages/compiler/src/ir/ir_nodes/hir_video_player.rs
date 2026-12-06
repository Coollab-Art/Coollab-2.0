// See `66-Video Playback Node.md`

use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, Format, InheritedRole, ProducedEncoding};

/// Plays back a video file, decoding frames sequentially with looping, at
/// its current time. See `66-Video Playback Node.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpVideoPlayer)]
pub struct HirVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    #[hir_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[hir_node(cpu_value_encodings)]
    pub current_time: InputPin<DtyTimePoint>,
}

impl HirVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }
}

impl HirVideoPlayer {
    /// Known from the decoded frames alone.
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (ProducedEncoding::AtRuntime, None)
    }
}

impl_ir_node!(HirVideoPlayer => DtyColorImage, VideoPlayer, produces Self::produces);
