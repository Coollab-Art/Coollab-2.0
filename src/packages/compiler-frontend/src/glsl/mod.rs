//! Generic GLSL plumbing shared across the compiler. Anything in this module
//! is safe to use on GLSL from any source. The exception is
//! [`apply_foreign_glsl_fixes`] in `foreign_glsl_fixes`: it applies leniency
//! that we deliberately only enable for shaders we don't author (ISF imports,
//! future Shadertoy imports). Coollab-authored GLSL must NOT route through it
//! -- the strict naga errors are what helps the node author find their mistake.
//!
//! [`apply_foreign_glsl_fixes`]: foreign_glsl_fixes::apply_foreign_glsl_fixes

pub mod ast;
mod ast_helpers;
mod foreign_glsl_fixes;
mod glsl_types;
mod to_naga;

pub use ast_helpers::*;
pub use foreign_glsl_fixes::*;
pub use glsl_types::*;
pub use to_naga::*;

/// The GLSL version we compile external shaders against. Shared by glsl-lang
/// preprocessing (`ast::parse`) and the `__VERSION__` define handed to naga
/// (`isf::compile`), so `#if __VERSION__` resolves identically in both.
pub const GLSL_VERSION: u16 = 450;
