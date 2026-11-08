//! ISF (Interactive Shader Format) parsing and compilation. Entry points:
//! [`IsfSource`], an ISF as a scene holds it - its code and the files it
//! reads - and [`DtnIsf`], the composite node built from it. [`ParsedIsf`] is
//! its header and code once parsed, derived and never stored. See
//! `105-Graph as Node and Ir Wrapper.md`.

mod compile;
mod dtn_isf_render_size_expression;
mod dtn_side_by_side;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;
mod source;

pub use compile::DtnIsf;
pub use dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
pub use dtn_side_by_side::DtnSideBySide;
pub use parse::{
    ImportedImage, IsfVersion, Meta, Metadata, ParsedIsf, Pass, PersistentBufferProps,
    VariableBlueprint, parse_isf,
};
pub use source::IsfSource;
