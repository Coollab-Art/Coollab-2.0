//! What a shader declares it needs, and how that becomes graph nodes. Works off
//! a `naga::Module`, so it serves GLSL-authored shaders (ISF, Shadertoy) and
//! WGSL ones alike - the `glsl` module's job ends at producing the module.
//! [`reflect_bind_group_layouts`], [`reflect_ubo_layout`] and
//! [`reflect_vertex_attributes`] read the declarations, [`BindGroupLayouts`]
//! turns the bind-group half into IR nodes, and [`ShaderInterface`] drives both
//! to give a pass node one flat pin per shader entry.

mod bind_group_layouts;
mod interface;
mod reflect;

pub use bind_group_layouts::BindGroupLayouts;
pub(crate) use interface::ShaderInterface;
pub use reflect::*;
