//! ISF (Interactive Shader Format) parsing and compilation. Entry point:
//! [`compile`] returns a single blackbox `IrNode`, nested by the caller. See
//! `105-Graph as Node and Ir Wrapper.md`.

mod compile;
mod dtn_isf_render_size_expression;
mod files;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;

pub use compile::DtnIsf;
pub use dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
pub use files::IsfFiles;
pub use parse::{
    ImportedImage, Isf, IsfVersion, Meta, Metadata, Pass, PersistentBufferProps, VariableBlueprint,
    parse_isf,
};
