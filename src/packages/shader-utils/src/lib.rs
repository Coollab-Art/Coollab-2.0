//! Shader plumbing shared by the compiler and the shader scene formats (ISF):
//! GLSL parsed to an AST, its compat fixes and its lowering to a
//! `naga::Module`, how a shader written for a GL host reads the images its host binds and the
//! code wired into its single values, and
//! the validator for shader code a user wrote, GLSL or
//! WGSL. Anything in this crate is safe to use on GLSL from any source. The exception is
//! [`apply_imported_glsl_fixes`] in `imported_glsl_fixes`: it applies leniency
//! that we deliberately only enable for shaders we do not author (ISF imports).
//! Coollab-authored GLSL must NOT route through it: the
//! strict naga errors are what helps the shader's author find their mistake.
//!
//! [`apply_imported_glsl_fixes`]: imported_glsl_fixes::apply_imported_glsl_fixes

pub mod ast;
mod ast_helpers;
mod gl_host;
mod image_reads;
mod imported_glsl_fixes;
mod logical_override;
mod scoped_rewrite;
mod texture_convention;
mod to_naga;
mod value_reads;

pub use ast_helpers::*;
pub use gl_host::*;
pub use image_reads::*;
pub use imported_glsl_fixes::*;
pub use logical_override::*;
pub use scoped_rewrite::*;
pub use texture_convention::*;
pub use to_naga::*;
pub use value_reads::*;

pub const GLSL_VERSION: u16 = 450;
