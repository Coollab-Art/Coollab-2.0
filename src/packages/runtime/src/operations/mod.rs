//! The wgpu-decoupled op descriptors the `compiler` builds and the `runtime`
//! executes: the lowered flat `OpSequenceDesc`, typed pins, sources, and the
//! `*Desc` types. The editable `IrnGraph` and `lower` (which turns it into an
//! `OpSequenceDesc`) live in the `compiler` crate. These hold no live wgpu
//! handles (the runtime materializes them), and are kept structurally separate
//! from the wgpu execution code elsewhere in `runtime`. See "Desc Pattern" in
//! CLAUDE.md, `85-IrGraph and OpList.md`, and `92-IR Layer in Compiler.md` (why
//! the IR moved to `compiler`).

mod frame_history_id;
mod gpu_desc;
mod interpolation_filter;
mod op_audio_input;
mod op_audio_volume;
mod op_bind_group;
mod op_bind_group_layout;
mod op_color_attachment;
mod op_convert;
mod op_convert_time_to_float;
mod op_depth_stencil_attachment;
mod op_fft;
mod op_flat_color;
mod op_frame_history_read;
mod op_frame_history_write;
mod op_image_size;
mod op_index_buffer;
mod op_load_image;
mod op_multi_channel_buffer_to_image;
mod op_per_channel;
mod op_render_pass;
mod op_render_pipeline;
mod op_render_size;
mod op_resize_image;
mod op_sequence_desc;
mod op_shader_module;
mod op_switcher;
mod op_uniform_buffer;
mod op_uninitialized_depth;
mod op_uninitialized_image;
mod op_vertex_buffer;
mod op_video_player;
mod operation_desc;
pub mod output_configuration;
mod pin;
pub mod prelude;
mod resize;
mod shader;
mod source;
mod typed_value;

pub use op_audio_input::*;
pub use op_audio_volume::*;
pub use op_bind_group::*;
pub use op_bind_group_layout::*;
pub use op_color_attachment::*;
pub use op_convert::*;
pub use op_convert_time_to_float::*;
pub use op_depth_stencil_attachment::*;
pub use op_fft::*;
pub use op_flat_color::*;
pub use op_frame_history_read::*;
pub use op_frame_history_write::*;
pub use op_image_size::*;
pub use op_index_buffer::*;
pub use op_load_image::*;
pub use op_multi_channel_buffer_to_image::*;
pub use op_per_channel::*;
pub use op_render_pass::*;
pub use op_render_pipeline::*;
pub use op_render_size::*;
pub use op_resize_image::*;
pub use op_shader_module::*;
pub use op_switcher::*;
pub use op_uniform_buffer::*;
pub use op_uninitialized_depth::*;
pub use op_uninitialized_image::*;
pub use op_vertex_buffer::*;
pub use op_video_player::*;
pub use wgpu; // TODO(RuntimeDesc) we should only expose a few parts (like the texture formats)
