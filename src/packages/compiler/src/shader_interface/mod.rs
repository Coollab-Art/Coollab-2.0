//! What a shader declares, reflected from a `naga::Module` (GLSL or WGSL;
//! `shader_utils` produces it from GLSL) - its bindings, vertex attributes, fragment outputs and
//! compute workgroup size - turned into the IrNodes a pass needs, so a pass composite never
//! hard-codes a binding or an attachment slot. Only the bind-group half is public - a vertex
//! layout or a color output is reached through the pass HirNode that owns the shader it was
//! reflected from.

mod bind_group_layout;
mod bind_group_layouts;
mod calls;
mod calls_elsewhere;
mod color_outputs;
mod cost;
mod fragment_stage;
mod interface;
mod length_reads;
mod mip_reads;
mod reflect;
mod texture_reads;
mod vertex_attributes;

pub use bind_group_layout::*;
pub use bind_group_layouts::BindGroupLayouts;
pub(crate) use calls::called_functions;
pub(crate) use calls_elsewhere::{calls_elsewhere, verify_calls_declared};
pub(crate) use color_outputs::ColorOutputs;
pub(crate) use cost::{
    INSTRUCTION_COST, calls_per_evaluation, entry_calls_per_evaluation, function_cost,
};
pub(crate) use fragment_stage::{FragmentStageUse, fragment_stage_uses};
pub(crate) use interface::{ShaderInterface, WrittenBindingKind, data_type_of_binding};
pub use reflect::*;
pub use texture_reads::TextureReads;
pub(crate) use texture_reads::{is_sampled_texture, sampled_storage};
pub(crate) use vertex_attributes::VertexAttributes;
