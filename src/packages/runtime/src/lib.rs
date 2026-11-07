//! Materializes a `crate::operations::RtFunctionDesc` into actual GPU/CPU
//! resources (textures, pipelines, audio captures, video decoders, NDI senders)
//! and runs the operation sequence each frame. `Runtime::render` is the
//! per-frame entry. App-agnostic: every app (editor, MapGyver, future tools)
//! drives the same `Runtime`. See `85-IrGraph and OpList.md` and
//! `5-Node Output Caching.md`.

// An `Operation` is `Send + Sync`, and the operations that own an `RtFunction`
// (the switcher's scenes and transition, `PerChannel`'s inner) make proving
// that recurse back through `Box<dyn Operation>` and on into wgpu's types.
// The default limit of 128 is not enough to unfold it.
#![recursion_limit = "256"]

// Lets the `EnumDataType` derive's emitted `::runtime::...` paths resolve when
// the deriving enum is defined inside this crate.
extern crate self as runtime;

mod audio;
mod executor;
mod flat_color_library;
pub mod gpu;
mod graph;
mod image_data;
mod index_buffer_data;
pub mod midi;
// Native only: loads the NDI runtime as a native library.
#[cfg(not(target_arch = "wasm32"))]
pub mod ndi;
pub mod operations;
mod output;
pub mod output_configuration;
mod prelude;
mod runtime_handle;
mod simulation;
mod system_variables;
mod text_data;
mod vertex_buffer_data;

pub use audio::AudioDeviceInfo;
pub use executor::Runtime;
pub use gpu::wgpu_context::{GpuDevice, WgpuContext}; // TODO(Runtime) WgpuContext should be private, owned by the Runtime? The editor's image export (`preview_png.rs`) goes through the Runtime today, so nothing else needs it
pub use gpu::wgpu_context::{
    configure_default_surface, prefer_non_srgb_surface_format, request_gpu,
};
pub use graph::Key;
pub use image_data::{ColorSpace, ImageData, PendingReadback, ReadbackData};
pub use output::{Output, PresentOutcome, PreviewRect};
pub use runtime_handle::RuntimeHandle;
pub use simulation::{DeviceLost, Simulation};
pub use system_variables::register_system_variables;
