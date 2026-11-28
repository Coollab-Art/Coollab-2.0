// See `66-Video Playback Node.md`

use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{ClockRole, InheritedRole, Produces};

/// Plays back a video file, decoding frames sequentially with looping, at
/// its current time. See `66-Video Playback Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpVideoPlayer)]
pub struct DtnVideoPlayer {
    pub label: Option<String>,
    pub path: PathBuf,
    #[data_node(inherited_role = InheritedRole::Clock(ClockRole::CurrentTime))]
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::TimePoint))]
    pub current_time: InputPin<DtyTimePoint>,
}

impl DtnVideoPlayer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }
}

impl DtnVideoPlayer {
    /// Known from the decoded frames alone.
    fn produces(&self) -> Produces {
        Produces::AtRuntime
    }
}

impl_ir_node!(DtnVideoPlayer => DtyColorImage, VideoPlayer, produces Self::produces);
