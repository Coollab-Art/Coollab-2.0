//! ISF (Interactive Shader Format) parsing and compilation. The entry point is
//! [`IsfSource`], an ISF as a scene holds it - its code and the files it
//! reads - which as a `SceneFormat` gives the ISF's pins and compiles it to a
//! module of its own, called by every graph placing it. [`ParsedIsf`] is its
//! header and code once parsed, derived and never stored. See
//! `214-Scene Formats.md` and `224-Scenes as Called Functions.md`.

mod buffer_reads;
mod compile;
mod dtn_isf_render_size_expression;
mod dtn_side_by_side;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;
mod source;

pub use dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
pub use dtn_side_by_side::DtnSideBySide;
pub use parse::{
    Header, ImportedImage, InputType, IsfVersion, ParsedIsf, Pass, PersistentBufferProps,
    VariableBlueprint, parse_isf,
};
pub use source::IsfSource;
