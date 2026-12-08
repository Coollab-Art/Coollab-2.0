//! What a shader format's code assumes of a texture it reads through its read functions
//! (`rewrite_image_reads`), which the compiler implements whatever is wired in: declared by the
//! format, carried by each read.

use slots::{AcceptedEncodings, Encoding, InputSlotContract, LeafType, SlotId};
use utils::Result;

/// The convention a shader's code reads its textures by, as the host it was written for binds
/// one. The read functions always answer the resolution in pixels and read the base level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureConvention {
    pub uv_origin: UvOrigin,
    pub edge: TextureEdge,
    /// What the code reads of a texture: what is wired in is converted into it.
    pub encoding: Encoding,
}

/// The corner of a texture a uv of `(0, 0)` reads, `x` to the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UvOrigin {
    /// GL's: `y` up.
    BottomLeft,
    /// WebGPU's and Vulkan's: `y` down.
    TopLeft,
}

/// What a texture reads past its edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureEdge {
    /// Its edge texel, as a sampler clamping to the edge does.
    ClampToEdgeTexel,
}

impl TextureConvention {
    /// An input `id` of code reading an image through its read functions by this convention: the
    /// function of a position wired into it composed where the code reads it, an image sampled
    /// there.
    pub fn function_input(&self, id: SlotId) -> Result<InputSlotContract> {
        InputSlotContract::new(
            id,
            LeafType::COLOR_IMAGE,
            AcceptedEncodings::only(self.encoding),
        )
        .carried_as_code()
    }
}
