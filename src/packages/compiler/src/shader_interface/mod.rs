//! What a shader declares, reflected from a `naga::Module` (GLSL or WGSL;
//! `glsl_utils` produces it from GLSL), turned into the graph nodes a pass
//! needs. Only the bind-group half is public - a vertex layout or a color
//! output is reached through the pass node that owns the shader it was
//! reflected from.

mod bind_group_layout;
mod bind_group_layouts;
mod color_outputs;
mod interface;
mod mip_reads;
mod reflect;
mod vertex_attributes;

pub use bind_group_layout::*;
pub use bind_group_layouts::BindGroupLayouts;
pub(crate) use color_outputs::ColorOutputs;
pub(crate) use interface::{ShaderInterface, WrittenBindingKind, data_type_of_binding};
pub use reflect::*;
pub(crate) use vertex_attributes::VertexAttributes;
