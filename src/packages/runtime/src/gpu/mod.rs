//! The GPU infrastructure the `Runtime` owns and threads through `GpuContext`,
//! shared by several subsystems. A helper used by a single operation lives in
//! that operation's file under `crate::operations` instead - see
//! `131-IrNode and Operation Folders.md`.

pub mod bilinear_filter;
pub(crate) mod buffer_pipeline;
pub mod cache_store;
pub mod capture;
pub(crate) mod dispatch;
pub mod encoding_conversion;
pub mod frame_encoder;
pub(crate) mod frames_in_flight;
pub(crate) mod memory_budget;
pub mod mip_level;
pub mod mipmap_pipeline;
pub(crate) mod readback;
pub mod resource_report;
pub mod shader_module;
pub mod shader_type;
pub mod texel_conversion;
pub mod texture_blitter;
pub mod wgpu_context;
