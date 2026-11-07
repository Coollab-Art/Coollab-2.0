//! Runs compiled functions. A `Runtime` holds what every function shares:
//! the GPU device and the caches on it, the audio input (`216-Shared Runtime
//! and Simulation.md`). `Runtime::instantiate`, or a `RuntimeHandle` on a
//! worker, instantiates a `crate::operations::Function` into a
//! `Simulation` - the live ops, their state and clock - which its owner (the
//! preview, an export, a test) steps and renders through the `Runtime`
//! (`217-Instantiation Off the UI Thread.md`). A render is a pull: every op
//! output has a content key, and only the ops whose key is not cached run,
//! all their GPU work recorded into one encoder submitted once
//! (`218-Keys and Pull Execution.md`). App-agnostic: every app (editor,
//! MapGyver, future tools) drives the same `Runtime`. See
//! `85-IrGraph and OpList.md`.

// Lets the `EnumDataType` derive's emitted `::runtime::...` paths resolve when
// the deriving enum is defined inside this crate.
extern crate self as runtime;

mod audio;
mod executor;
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
    OutOfGpuMemory, configure_default_surface, prefer_non_srgb_surface_format, request_gpu,
};
pub use graph::Key;
pub use image_data::{ColorSpace, ImageData, PendingReadback, ReadbackData};
pub use output::{Output, PresentOutcome, PreviewRect};
pub use runtime_handle::RuntimeHandle;
pub use simulation::{DeviceLost, Simulation};
pub use system_variables::register_system_variables;
