//! What a shader format's code assumes of a texture it reads through its read functions
//! (`rewrite_image_reads`), which the compiler implements whatever is wired in: declared by the
//! format, carried by each read.

use slots::{Encoding, InputSlotContract, LeafType, SlotId};

/// The convention a shader's code reads its textures by, as the host it was written for binds
/// one: GL's, a uv of `(0, 0)` its bottom-left corner, `y` up, its edge texel read past its edge.
/// The read functions always answer the resolution in pixels and read the base level. See
/// `335-Colour Spaces.md`.
// TODO(Compiler) a convention whose textures repeat past their edge (the Shadertoy rewrite, a
// channel's wrap setting) adds the edge back as a field, and one whose uv's origin is top-left
// (WebGPU's, Vulkan's) the origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureConvention {
    /// What the code reads of a texture: what is wired in is converted into it.
    pub encoding: Encoding,
}

impl TextureConvention {
    /// An input `id` of code reading an image through its read functions by this convention: the
    /// function of a position wired into it composed where the code reads it, an image sampled
    /// there.
    pub fn function_input(&self, id: SlotId) -> InputSlotContract {
        InputSlotContract::read_by_code(id, LeafType::COLOR_OF_A_POSITION_2D, self.encoding)
    }
}
