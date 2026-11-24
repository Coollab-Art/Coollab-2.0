//! ISF (Interactive Shader Format) parsing and compilation. The entry point is
//! [`IsfSource`], an ISF as a scene holds it - its code and the files it
//! reads - which as a `SceneFormat` gives the ISF's pins and builds its
//! graph, which the compiler compiles to a module of its own, called by every
//! graph placing it. [`ParsedIsf`] is its
//! header and code once parsed, derived and never stored. See
//! `214-Scene Formats.md` and `224-Scenes as Called Functions.md`.
//!
//! An ISF reads and outputs `Color`s, sRGB with straight alpha as VVISF-GL
//! hands them to a shader. A pass with no format of its own renders in the
//! join of the encodings its image inputs arrive in, known at runtime and
//! declared to the caller as `Produces::Join`, or in 8 bits for a generator;
//! a FLOAT pass in 32-bit floats, a PERSISTENT one in 16-bit floats, both
//! keeping an overshoot.

mod buffer_reads;
mod compile;
mod dtn_isf_render_size_expression;
mod dtn_side_by_side;
mod glsl_transforms;
mod inputs;
mod interface;
mod parse;
mod pass_nodes;
mod pass_shaders;
mod shader_code;
mod source;

pub use dtn_side_by_side::DtnSideBySide;
pub use parse::{ParsedIsf, parse_isf};
pub use source::IsfSource;
