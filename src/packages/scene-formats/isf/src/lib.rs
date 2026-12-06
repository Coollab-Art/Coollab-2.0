//! ISF (Interactive Shader Format) parsing and compilation. The entry point is
//! [`IsfSource`], an ISF as a scene holds it - its code and the files it
//! reads - which as a `SceneFormat` gives the ISF's pins and builds its
//! graph, which the compiler compiles to an executable of its own, called by every
//! graph placing it. [`ParsedIsf`] is its
//! header and code once parsed, derived and never stored. See
//! `214-Scene Formats.md` and `224-Scenes as Called Functions.md`. What each
//! pass renders into is `compile::pass_target`'s. A single-pass ISF reading no
//! image is a function of a position instead (`function`), returned as its
//! code, which its reader composes.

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
pub use compile::IsfLevels;
pub use source::IsfSource;
