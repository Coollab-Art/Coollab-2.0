//! ISF (Interactive Shader Format) parsing and compilation. Entry point:
//! [`DtnIsf`], the composite node built from an ISF file's content. See
//! `105-Graph as Node and Ir Wrapper.md`.

mod compile;
mod dtn_isf_render_size_expression;
mod dtn_side_by_side;
mod files;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;
mod shader;

pub use compile::DtnIsf;
pub use dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
pub use dtn_side_by_side::DtnSideBySide;
pub use files::IsfFiles;
pub use parse::{
    ImportedImage, Isf, IsfVersion, Meta, Metadata, Pass, PersistentBufferProps, VariableBlueprint,
    parse_isf,
};
pub use shader::Shader;
