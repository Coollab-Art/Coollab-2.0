//! The wgpu-decoupled op descriptors the `compiler` builds and the `runtime`
//! executes: the lowered flat `OpSequenceDesc`, typed pins, sources, and the
//! `*Desc` types. The editable `IrnGraph` and `lower` (which turns it into an
//! `OpSequenceDesc`) live in the `compiler` crate. These hold no live wgpu
//! handles (the runtime materializes them), and are kept structurally separate
//! from the wgpu execution code elsewhere in `runtime`. See "Desc Pattern" in
//! CLAUDE.md, `85-IrGraph and OpList.md`, and `92-IR Layer in Compiler.md` (why
//! the IR moved to `compiler`).

mod gpu_desc;
pub mod op_animate_text_fall;
pub mod op_animate_text_rotate;
pub mod op_animate_text_scale;
mod op_audio_input;
mod op_audio_volume;
mod op_convert;
pub mod op_extract_glyph_atlas_image;
mod op_fft;
mod op_flat_color;
mod op_frame_history_read;
mod op_frame_history_write;
mod op_generate_glyph_atlas;
mod op_load_font;
mod op_load_image;
mod op_make_render_pipeline;
mod op_make_shader;
mod op_per_channel;
mod op_markdown_to_rich_text;
mod op_plain_text_to_rich_text;
mod op_render_pass;
mod op_render_size;
mod op_render_text;
mod op_resize_image;
mod op_sequence_desc;
mod op_shape_text;
mod op_switcher;
mod op_uniform_buffer;
mod op_video_player;
mod operation_desc;
pub mod output_configuration;
mod pin;
pub mod prelude;
mod resize;
mod shader;
mod frame_history_id;
mod source;
mod typed_value;

pub use op_animate_text_fall::*;
pub use op_animate_text_rotate::*;
pub use op_audio_input::*;
pub use op_audio_volume::*;
pub use op_convert::*;
pub use op_extract_glyph_atlas_image::*;
pub use op_fft::*;
pub use op_flat_color::*;
pub use op_frame_history_read::*;
pub use op_frame_history_write::*;
pub use op_generate_glyph_atlas::*;
pub use op_load_font::*;
pub use op_load_image::*;
pub use op_make_render_pipeline::*;
pub use op_make_shader::*;
pub use op_per_channel::*;
pub use op_markdown_to_rich_text::*;
pub use op_plain_text_to_rich_text::*;
pub use op_render_pass::*;
pub use op_render_size::*;
pub use op_render_text::*;
pub use op_resize_image::*;
pub use op_shape_text::*;
pub use op_switcher::*;
pub use op_uniform_buffer::*;
pub use op_video_player::*;
pub use wgpu; // TODO(RuntimeDesc) we should only expose a few parts (like the texture formats)
