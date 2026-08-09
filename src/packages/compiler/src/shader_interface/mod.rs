//! What a shader declares it needs, and how that becomes graph nodes. Works off
//! a `naga::Module`, so it serves GLSL-authored shaders (ISF, Shadertoy) and
//! WGSL ones alike - the `glsl` module's job ends at producing the module.
//! [`reflect_bind_group_layouts`], [`reflect_ubo_layout`] and
//! [`reflect_vertex_attributes`] read the declarations; [`BindGroupLayouts`] and
//! [`VertexAttributes`] turn each half into IR nodes; [`ShaderInterface`] drives
//! the bind-group side to give a pass node one flat pin per shader entry. Only
//! the bind-group half is public - a vertex layout is reached through the pass
//! node that owns the shader it was reflected from.

mod bind_group_layouts;
mod interface;
mod reflect;
mod vertex_attributes;

pub use bind_group_layouts::BindGroupLayouts;
pub(crate) use interface::ShaderInterface;
pub use reflect::*;
pub(crate) use vertex_attributes::VertexAttributes;
