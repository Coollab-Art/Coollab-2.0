//! Generic GLSL plumbing shared by the shader scene formats (ISF, Shadertoy):
//! parsing to an AST, compat fixes, and lowering to a `naga::Module`.
//! Anything in this crate is safe to use on GLSL from any source. The exception is
//! [`apply_foreign_glsl_fixes`] in `foreign_glsl_fixes`: it applies leniency
//! that we deliberately only enable for shaders we don't author (ISF imports,
//! Shadertoy imports). Coollab-authored GLSL must NOT route through it: the
//! strict naga errors are what helps the node author find their mistake.
//!
//! [`apply_foreign_glsl_fixes`]: foreign_glsl_fixes::apply_foreign_glsl_fixes

pub mod ast;
mod ast_helpers;
mod foreign_glsl_fixes;
mod scoped_rewrite;
mod to_naga;
mod logical_override;

pub use ast_helpers::*;
pub use foreign_glsl_fixes::*;
pub use scoped_rewrite::*;
pub use to_naga::*;
pub use logical_override::*;

pub const GLSL_VERSION: u16 = 450;
