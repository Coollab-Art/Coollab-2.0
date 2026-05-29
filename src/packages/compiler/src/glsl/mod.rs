//! Generic GLSL plumbing shared across the compiler. Anything in this module
//! is safe to use on GLSL from any source. The exception is
//! [`apply_external_glsl_fixes`] in `external_compat`: it applies leniency
//! that we deliberately only enable for shaders we don't author (ISF imports,
//! future Shadertoy imports). Coollab-authored GLSL must NOT route through it
//! -- the strict naga errors are what helps the node author find their mistake.
//!
//! [`apply_external_glsl_fixes`]: external_compat::apply_external_glsl_fixes

mod external_compat;
mod source;
mod to_naga;
mod ubo_layout;

pub use external_compat::*;
pub use source::*;
pub use to_naga::*;
pub use ubo_layout::*;
