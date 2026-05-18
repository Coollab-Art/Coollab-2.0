//! Materializes a `runtime_desc::RuntimeGraphDesc` into actual GPU/CPU
//! resources (textures, pipelines, audio captures, video decoders, NDI senders)
//! and runs the graph each frame. `Runtime::render` is the per-frame entry; it
//! walks the graph in topological order, batching consecutive GPU nodes into
//! one `wgpu::CommandEncoder` and flushing only when a CPU node consumes a GPU
//! result. App-agnostic: every app (editor, MapGyver, future tools) drives the
//! same `Runtime`. See `Post-Mortems/1-RuntimeGraph Execution.md` and
//! `Post-Mortems/5-Node Output Caching.md`.

mod audio_capture;
mod execution_context;
pub mod gpu;
mod image_data;
mod image_library;
pub mod midi;
mod multi_channel_buffer_data;
pub mod ndi;
#[allow(non_camel_case_types, dead_code)]
mod ndi_ffi;
mod output;
mod prelude;
pub mod render_loop;
mod resource_store;
mod rtn_audio_input;
mod rtn_fft;
mod rtn_load_image;
mod rtn_per_channel;
mod rtn_subgraph;
mod rtn_switcher;
mod rtn_video_player;
mod rtn_volume;
mod runtime;
mod runtime_data;
mod runtime_graph;
mod runtime_node;
mod version_context;
mod wgpu_context;

pub use audio_capture::AudioDeviceInfo;
pub use image_data::{ImageData, PendingReadback, ReadbackData};
pub use output::{Output, PreviewRect};
pub use runtime::Runtime;
pub use wgpu_context::WgpuContext; // TODO(Runtime) should be private? and owned by the Runtime? Probably not because it is used to create both a Runtime and an ImageExporter
pub use wgpu_context::{configure_default_surface, prefer_non_srgb_surface_format};
