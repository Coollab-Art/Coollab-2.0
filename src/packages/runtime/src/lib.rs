//! Materializes a `runtime_desc::RuntimeGraphDesc` into actual GPU/CPU
//! resources (textures, pipelines, audio captures, video decoders, NDI senders)
//! and runs the graph each frame. `Runtime::render` is the per-frame entry.
//! App-agnostic: every app (editor, MapGyver, future tools) drives the same
//! `Runtime`. See `1-RuntimeGraph Execution.md` and `5-Node Output Caching.md`.

mod audio;
mod graph;
pub mod gpu;
mod image_data;
mod image_library;
pub mod midi;
pub mod ndi;
mod output;
mod prelude;
pub mod render_loop;
mod rtn_load_image;
mod rtn_subgraph;
mod rtn_switcher;
mod rtn_video_player;
mod runtime;

pub use audio::AudioDeviceInfo;
pub use gpu::wgpu_context::WgpuContext; // TODO(Runtime) should be private? and owned by the Runtime? Probably not because it is used to create both a Runtime and an ImageExporter
pub use gpu::wgpu_context::{configure_default_surface, prefer_non_srgb_surface_format};
pub use image_data::{ImageData, PendingReadback, ReadbackData};
pub use output::{Output, PreviewRect};
pub use runtime::Runtime;
