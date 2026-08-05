//! One file per `IrNode` variant - the editable IR struct plus its `impl IrNodeView`
//! (pin shape). The enum, dispatch, `IntoIrNode` wiring, and `IrnGraph` live in
//! the parent `ir` module; each operation's lowered `Op*Desc` + `Operation`
//! executor stay in the `runtime` crate. See `92-IR Layer in Compiler.md`.

mod irn_audio_input;
mod irn_audio_volume;
mod irn_constant;
mod irn_convert;
mod irn_current_date;
mod irn_fft;
mod irn_flat_color;
mod irn_frame_history_read;
mod irn_frame_history_write;
mod irn_extract_glyph_atlas_image;
pub mod irn_animate_text_fall;
mod irn_graph_input;
mod irn_load_image;
mod irn_make_render_pipeline;
mod irn_make_shader;
mod irn_per_channel;
mod irn_markdown_to_rich_text;
mod irn_plain_text_to_rich_text;
mod irn_render_pass;
mod irn_render_size;
mod irn_render_size_expression;
mod irn_resize_image;
mod irn_switcher;
mod irn_time;
mod irn_uniform_buffer;
mod irn_variable;
mod irn_video_player;
mod irn_load_font;
mod irn_shape_text;
mod irn_generate_glyph_atlas;
mod irn_render_text;

pub use irn_audio_input::*;
pub use irn_audio_volume::*;
pub use irn_constant::*;
pub use irn_convert::*;
pub use irn_current_date::*;
pub use irn_fft::*;
pub use irn_flat_color::*;
pub use irn_frame_history_read::*;
pub use irn_frame_history_write::*;
pub use irn_extract_glyph_atlas_image::*;
pub use irn_animate_text_fall::*;
pub use irn_graph_input::*;
pub use irn_load_image::*;
pub use irn_make_render_pipeline::*;
pub use irn_make_shader::*;
pub use irn_per_channel::*;
pub use irn_markdown_to_rich_text::*;
pub use irn_plain_text_to_rich_text::*;
pub use irn_render_pass::*;
pub use irn_render_size::*;
pub use irn_render_size_expression::*;
pub use irn_resize_image::*;
pub use irn_switcher::*;
pub use irn_time::*;
pub use irn_uniform_buffer::*;
pub use irn_variable::*;
pub use irn_video_player::*;
pub use irn_load_font::*;
pub use irn_shape_text::*;
pub use irn_generate_glyph_atlas::*;
pub use irn_render_text::*;
