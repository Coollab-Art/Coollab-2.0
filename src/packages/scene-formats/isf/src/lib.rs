//! ISF (Interactive Shader Format) parsing and compilation. The entry point is
//! [`IsfSource`], an ISF as a scene holds it - its code and the files it
//! reads - which as a `SceneFormat` gives the ISF's pins and builds its
//! graph, which the compiler compiles to an executable of its own, called by every
//! graph placing it. [`ParsedIsf`] is its
//! header and code once parsed, derived and never stored. See
//! `214-Scene Formats.md` and `224-Scenes as Called Functions.md`. What each
//! pass renders into is `compile::pass_target`'s. An ISF with no vertex shader
//! of its own is a function of a position instead, every pass of it
//! (`function`): its last pass's function, which its reader composes, or the
//! buffer it renders into. It reads each image - an input, audio, an IMPORTED
//! one, a buffer - through its read functions, and a read none expresses
//! (`textureGather`), or every read of a sampler the rewrite cannot follow,
//! from the texture of what is wired in. Its numbers read code as a Brick's
//! inputs do: a pass's stages call stubs, the vertex stage refusing a function
//! of a position; one a WIDTH or HEIGHT reads stays data
//! (`345-ISF Numbers Read by Code.md`).

mod buffer_reads;
mod compile;
mod function;
mod glsl_transforms;
mod hir_isf_render_size_expression;
mod hir_side_by_side;
mod inputs;
mod interface;
mod parse;
mod pass_nodes;
mod pass_shaders;
mod shader_code;
mod source;

pub use hir_side_by_side::HirSideBySide;
pub use parse::{ParsedIsf, parse_isf};
pub use source::IsfSource;
