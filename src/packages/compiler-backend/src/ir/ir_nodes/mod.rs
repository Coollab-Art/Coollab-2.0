//! One file per `IrNode` variant - the editable IR struct plus its `impl IrNodeView`
//! (pin shape). The enum, dispatch, `IntoIrNode` wiring, and `IrnGraph` live in
//! the parent `ir` module; each operation's lowered `Op*Desc` + `Operation`
//! executor stay in the `runtime` crate. See `92-IR Layer in Compiler.md`.

mod irn_audio_input;
mod irn_audio_volume;
mod irn_bind_group;
mod irn_bind_group_layout;
mod irn_constant;
mod irn_convert;
mod irn_convert_time_to_float;
mod irn_current_date;
mod irn_fft;
mod irn_flat_color;
mod irn_frame_history_read;
mod irn_frame_history_write;
mod irn_graph_input;
mod irn_image_size;
mod irn_index_buffer;
mod irn_init_depth;
mod irn_load_image;
mod irn_multi_channel_buffer_to_image;
mod irn_per_channel;
mod irn_render_pass;
mod irn_render_pipeline;
mod irn_render_size;
mod irn_render_size_expression;
mod irn_resize_image;
mod irn_shader_module;
mod irn_switcher;
mod irn_uniform_buffer;
mod irn_variable;
mod irn_vertex_buffer;
mod irn_vertex_buffer_layout;
mod irn_video_player;

pub use irn_audio_input::*;
pub use irn_audio_volume::*;
pub use irn_bind_group::*;
pub use irn_bind_group_layout::*;
pub use irn_constant::*;
pub use irn_convert::*;
pub use irn_convert_time_to_float::*;
pub use irn_current_date::*;
pub use irn_fft::*;
pub use irn_flat_color::*;
pub use irn_frame_history_read::*;
pub use irn_frame_history_write::*;
pub use irn_graph_input::*;
pub use irn_image_size::*;
pub use irn_index_buffer::*;
pub use irn_init_depth::*;
pub use irn_load_image::*;
pub use irn_multi_channel_buffer_to_image::*;
pub use irn_per_channel::*;
pub use irn_render_pass::*;
pub use irn_render_pipeline::*;
pub use irn_render_size::*;
pub use irn_render_size_expression::*;
pub use irn_resize_image::*;
pub use irn_shader_module::*;
pub use irn_switcher::*;
pub use irn_uniform_buffer::*;
pub use irn_variable::*;
pub use irn_vertex_buffer::*;
pub use irn_vertex_buffer_layout::*;
pub use irn_video_player::*;
