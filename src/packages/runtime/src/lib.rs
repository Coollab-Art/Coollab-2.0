//! Runs compiled executables, for any app (editor, MapGyver, future tools). A
//! `Runtime` holds what every executable shares: the GPU device and the
//! caches on it, the audio input. A `Simulation` is an `Executable`
//! instantiated - the executable loaded, its state and clock - which its owner
//! (the preview, an export, a test) steps and renders through the
//! `Runtime`. See `216-Shared Runtime and Simulation.md`.

// Proving a `Simulation` is `Send` (a worker instantiates one) unfolds every
// op and wgpu's types deeper than the default limit of 128.
#![recursion_limit = "256"]
// Never panic, even on programming errors (`guidelines/GENERAL.md`): an index
// out of range is one more panic to refuse. Test code is exempt (`clippy.toml`).
#![warn(clippy::indexing_slicing)]

// Lets the `EnumDataType` derive's emitted `::runtime::...` paths resolve when
// the deriving enum is defined inside this crate.
extern crate self as runtime;
// Depended on for its build script, which puts FFmpeg's libraries beside what links them.
#[cfg(not(target_arch = "wasm32"))]
use ffmpeg_prebuilt as _;

mod audio;
mod buffer_data;
mod clock;
mod count_data;
mod counters;
pub mod debug_options;
mod executor;
mod files;
pub mod gpu;
mod graph;
mod image_data;
mod index_buffer_data;
mod jobs;
mod live_clock;
mod node_id;
mod op_profiler;
// Native only: loads the NDI runtime as a native library.
#[cfg(not(target_arch = "wasm32"))]
pub mod ndi;
pub mod operations;
mod output;
pub mod output_configuration;
mod prelude;
mod runtime_handle;
mod scene_id;
mod simulation;
mod tables;
mod text_data;
mod value_store;
mod vertex_buffer_data;
mod wall_clock;

pub use audio::AudioDeviceInfo;
pub use buffer_data::{
    BoolByte, BufferData, BufferElement, OpaqueSrgbF64, PendingBufferReadback, StraightSrgbF64,
    TextColumn, TextColumnBuilder, buffer_element_size_in_bytes,
};
pub use clock::Clock;
pub use count_data::{CountData, GpuCount};
pub use counters::{Counter, CounterSnapshot};
pub use executor::{ArgumentProvider, EntryParameter, Runtime, roles_only};
pub use gpu::cache_store::{CacheReport, MemoryBytes, OutputsOfKind};
pub use gpu::capture::{GpuCapture, GraphicsDebugger, graphics_debugger, verify_graphics_debugger};
pub use gpu::frames_in_flight::FramesInFlight;
pub use gpu::readback::PendingReadback;
pub use gpu::resource_report::{GpuAllocatorTotals, GpuResourceReport, HeldResources};
pub use gpu::wgpu_context::{GpuDevice, WgpuContext}; // TODO(Runtime) WgpuContext should be private, owned by the Runtime? The editor's image export (`preview_png.rs`) goes through the Runtime today, so nothing else needs it
pub use gpu::wgpu_context::{
    GpuFeatureMissing, OutOfGpuMemory, configure_default_surface, new_instance,
    prefer_non_srgb_surface_format, request_gpu,
};
pub use graph::{CallPath, Data, ENTRY_PLACEMENT, Key, PullKind};
pub use image_data::{
    Converted, ImageData, ImageSpan, Outside, PendingImageReadback, ReadbackData,
    format_of_texture, texture_format_of,
};
pub use jobs::{
    Await, AwaitedEvaluation, EvaluationMode, InlineSpawn, Job, JobCompleter, JobHandle, JobLane, JobPriority,
    JobSuccession, JobWork, Live, LiveEvaluation, PendingJobs, Placeholder, ReadbackJob, Spawn,
};
pub use live_clock::{LiveClock, PlaybackSpeed};
pub use node_id::{NodeId, UiNodePath, attached_to_ui_node};
pub use op_profiler::{
    NodeCost, OpCallId, OpOutcome, OpProfiler, OpSample, OpStatistics, PullGpuTime, PullOutcome,
    PullProfile,
};
pub use operations::prelude::OperationKind;
pub use output::{Output, PresentOutcome, PreviewRect};
pub use runtime_handle::RuntimeHandle;
pub use scene_id::SceneId;
pub use simulation::{DeviceLost, Simulation};
pub use tables::{AuthoredTables, ColumnCells, ColumnId, TableCells, TableCellsSource, TableId};
pub use value_store::{
    AppliedWrite, BuiltInValue, EntryDeclaration, SetOutcome, SharedValueId, StoredRead, ValueKey,
    ValueStore, WriteOrigin,
};
pub use wall_clock::wall_clock_date;

/// Counts the unit tests' allocations, per thread too: what says the audio
/// callback allocates nothing.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();
