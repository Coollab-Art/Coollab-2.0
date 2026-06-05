//! ISF (Interactive Shader Format) parsing and compilation. Entry point:
//! [`compile`] returns a [`CompiledModule`] ready for
//! [`crate::link::link_chain`]. See `71-Compiled Module and Linker.md` for the broader
//! CompiledModule/Linker design.
//!
//! [`CompiledModule`]: crate::compiled_module::CompiledModule

mod compile;
mod glsl_transforms;
mod inputs;
mod parse;
mod pass_nodes;

pub use compile::compile;
pub use parse::{
    Isf, IsfVersion, ImportedImage, Meta, Metadata, Pass, PersistentBufferProps, VariableBlueprint,
    parse_isf,
};
