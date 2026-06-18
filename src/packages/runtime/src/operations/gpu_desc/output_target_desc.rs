use crate::operations::prelude::*;

/// Where a fullscreen shader renders its output.
#[derive(Debug, Clone)]
pub enum OutputTargetDesc {
    /// Acquire a fresh texture from the TexturePool (freed when no longer referenced).
    TransientTexture,
    /// Render to the write side of a PingPongTexture resource, then swap.
    PingPongWrite { resource_index: ResourceIndex },
}
