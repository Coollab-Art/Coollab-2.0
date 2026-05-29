//! ISF (Interactive Shader Format) parsing and compilation. Entry point:
//! [`compile`] returns a [`CompiledModule`] ready for
//! [`crate::link::link_chain`]. See post-mortem 71 for the broader
//! CompiledModule/Linker design.
//!
//! [`CompiledModule`]: crate::compiled_module::CompiledModule

mod compile;
mod inputs;
mod macros;
mod parse;
mod pass_nodes;

pub use compile::compile;
pub use parse::{
    Isf, IsfVersion, ImportedImage, Meta, Metadata, Pass, PersistentBufferProps, VariableBlueprint,
    parse_isf,
};
