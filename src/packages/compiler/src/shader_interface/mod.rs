//! What a shader declares it needs, and how that becomes graph nodes. Works off
//! a `naga::Module`, so it serves GLSL-authored shaders (ISF, Shadertoy) and
//! WGSL ones alike - the `glsl` module's job ends at producing the module.
//! [`reflect_bind_group_layouts`], [`reflect_ubo_layout`],
//! [`reflect_vertex_attributes`], [`reflect_fragment_outputs`] and
//! [`reflect_compute_workgroup_size`] read the declarations;
//! [`BindGroupLayouts`], [`VertexAttributes`] and [`ColorOutputs`] turn each
//! part into what the graph needs; [`ShaderInterface`] drives the bind-group
//! side to give a pass node one flat pin per shader entry it *reads* - a
//! storage texture is the exception, being something the pass writes, so it
//! comes back as an output for the pass to allocate. Only the bind-group half
//! is public - a vertex layout or a color output is reached through the pass
//! node that owns the shader it was reflected from.

mod bind_group_layout;
mod bind_group_layouts;
mod color_outputs;
mod interface;
mod reflect;
mod vertex_attributes;

pub use bind_group_layout::*;
pub use bind_group_layouts::{BindGroupLayouts, PassBinding};
pub(crate) use color_outputs::ColorOutputs;
pub(crate) use interface::{ShaderInterface, StorageTextureBinding};
pub use reflect::*;
pub(crate) use vertex_attributes::VertexAttributes;
