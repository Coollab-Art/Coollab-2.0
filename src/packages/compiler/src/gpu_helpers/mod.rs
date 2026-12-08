//! Composite HirNodes that stand for a whole piece of GPU rendering plumbing - a
//! fullscreen pass, a mesh draw, a compute dispatch, a fresh cleared
//! attachment, a depth visualization - so a
//! caller wires one HirNode instead of the dozen `ir_nodes` it expands into. None
//! of them survives expansion: they have no `IrNode` variant, which is what
//! separates this folder from `ir/ir_nodes/` (and why it sits outside `ir/` -
//! see `145-Compiler Crate Merge.md`).

mod enum_position;
mod function_pass;
mod function_shader;
mod hir_all_in_one_compute_pass;
mod hir_bake;
mod hir_constant_sampler;
mod hir_depth_to_image;
mod hir_fullscreen_pass;
mod hir_initial_color_attachment;
mod hir_initial_depth_stencil_attachment;
mod hir_mesh_pass;
mod hir_plot;
mod hir_ramp;
mod hir_texture_reading_pass;
mod texture_style_reads;
mod uniform_fields;

pub(crate) use enum_position::{
    enum_position_constants_wgsl, enum_position_pin, option_constant, option_constants_wgsl,
};
pub use function_shader::ImageFilter;
pub(crate) use function_shader::{
    FunctionCode, FunctionLeaf, FunctionShader, HEIGHT_FIELD, ImageSpanNames, LeafBinding,
    LeafBindingKind, LeafKind, LeafName, LeafNames, REFERENCE_FRAME_HEIGHT_IN_PIXELS,
    UNIFORM_STRUCT, UNIFORM_VARIABLE, WHITE_AT_ALPHA_ENCODING, WIDTH_FIELD, bind_image_span,
    code_encoding_read_as, conversions_wgsl, encoding_read_as, flags_table_wgsl, footprint_wgsl,
    needs_the_fragment_stage_error, reads_images_of, reference_footprint, set_footprint_wgsl,
    white_at_alpha_wgsl,
};
pub use hir_all_in_one_compute_pass::*;
pub use hir_bake::*;
pub use hir_constant_sampler::*;
pub use hir_depth_to_image::*;
pub use hir_fullscreen_pass::*;
pub use hir_initial_color_attachment::*;
pub use hir_initial_depth_stencil_attachment::*;
pub use hir_mesh_pass::*;
pub use hir_plot::HirPlot;
pub(crate) use hir_plot::{is_a_plot, is_shown_as_a_plot};
pub use hir_ramp::HirRamp;
pub(crate) use hir_ramp::{is_a_ramp, is_shown_as_a_ramp};
pub use hir_texture_reading_pass::HirTextureReadingPass;
pub use texture_style_reads::texture_style_read_size_type;
pub(crate) use texture_style_reads::{
    ReadAdapters, add_texture_reading_part, texture_style_read_size,
};
pub(crate) use uniform_fields::UniformFields;

pub use crate::shader_interface::TextureReads;
