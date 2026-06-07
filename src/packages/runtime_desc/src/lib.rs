//! Wgpu-decoupled descriptors that the `compiler` produces and the `runtime`
//! consumes. Every `*Desc` type (e.g. `BindGroupDesc`, `RenderPipelineDesc`,
//! `RuntimeGraphDesc`) describes "what to build" without holding live wgpu
//! handles, so the compiler can be tested without a GPU and the runtime owns
//! all materialization. See "Desc Pattern" in CLAUDE.md.

mod gpu_desc;
pub mod output_configuration;
pub mod prelude;
pub mod print_runtime_graph_desc;
mod resize;
mod resource_desc;
mod source;
mod resource_id;
mod runtime_graph_desc;
mod runtime_node_desc;
mod runtime_node_id;

pub use wgpu; // TODO(RuntimeDesc) we should only expose a few parts (like the texture formats)
