//! ISF (Interactive Shader Format) parsing and compilation. Entry point:
//! [`compile`] returns a single blackbox `IrNode`, nested by the caller or
//! composed into a scene by [`crate::link::link_chain`]. See
//! `105-Graph as Node and Ir Wrapper.md`.

mod compile;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;

pub use compile::compile;
pub use parse::{
    ImportedImage, Isf, IsfVersion, Meta, Metadata, Pass, PersistentBufferProps, VariableBlueprint,
    parse_isf,
};
