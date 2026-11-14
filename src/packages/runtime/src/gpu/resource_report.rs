//! What the GPU holds, as wgpu counts it: live objects and their memory, and
//! the allocator's view where the backend sub-allocates.

use crate::gpu::cache_store::CacheReport;

/// What the runtime holds: the GPU's objects and its cache store.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HeldResources {
    pub gpu: GpuResourceReport,
    pub cache: CacheReport,
}

impl HeldResources {
    /// Every count and byte total, named, always in this order: what a soak
    /// watches for growth.
    pub fn gauges(&self) -> [(&'static str, u64); 17] {
        let gpu = &self.gpu;
        let cache = &self.cache;
        [
            ("buffers", gpu.buffers),
            ("textures", gpu.textures),
            ("texture views", gpu.texture_views),
            ("bind groups", gpu.bind_groups),
            ("render pipelines", gpu.render_pipelines),
            ("compute pipelines", gpu.compute_pipelines),
            ("shader modules", gpu.shader_modules),
            ("samplers", gpu.samplers),
            ("buffer bytes", gpu.buffer_bytes),
            ("texture bytes", gpu.texture_bytes),
            ("memory allocations", gpu.memory_allocations),
            ("cache entries", cache.entries),
            ("cache memos", cache.memos),
            ("cache bytes on the GPU", cache.bytes.vram),
            ("cache bytes in RAM", cache.bytes.ram),
            ("free textures", cache.free_textures),
            ("free buffers", cache.free_buffers),
        ]
    }
}

/// A snapshot of wgpu's own counters (its `counters` feature).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct GpuResourceReport {
    pub buffers: u64,
    pub textures: u64,
    pub texture_views: u64,
    pub bind_groups: u64,
    pub render_pipelines: u64,
    pub compute_pipelines: u64,
    pub shader_modules: u64,
    pub samplers: u64,
    pub buffer_bytes: u64,
    pub texture_bytes: u64,
    pub memory_allocations: u64,
}

/// What the driver's allocator says, where the backend sub-allocates.
/// Costlier than the counts: wgpu lists every allocation to sum them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct GpuAllocatorTotals {
    /// What the allocations use.
    pub allocated_bytes: u64,
    /// What the blocks the allocations live in reserve: fragmentation shows
    /// as the gap with `allocated_bytes`.
    pub reserved_bytes: u64,
}

impl GpuAllocatorTotals {
    pub(crate) fn of(device: &wgpu::Device) -> Option<Self> {
        device.generate_allocator_report().map(|report| Self {
            allocated_bytes: report.total_allocated_bytes,
            reserved_bytes: report.total_reserved_bytes,
        })
    }
}

impl GpuResourceReport {
    pub(crate) fn of(device: &wgpu::Device) -> Self {
        let hal = device.get_internal_counters().hal;
        // A count below zero would be wgpu's own bookkeeping gone wrong:
        // there is nothing truer to show for it than none.
        let count =
            |counter: &wgpu::wgt::InternalCounter| u64::try_from(counter.read()).unwrap_or(0);
        Self {
            buffers: count(&hal.buffers),
            textures: count(&hal.textures),
            texture_views: count(&hal.texture_views),
            bind_groups: count(&hal.bind_groups),
            render_pipelines: count(&hal.render_pipelines),
            compute_pipelines: count(&hal.compute_pipelines),
            shader_modules: count(&hal.shader_modules),
            samplers: count(&hal.samplers),
            buffer_bytes: count(&hal.buffer_memory),
            texture_bytes: count(&hal.texture_memory),
            memory_allocations: count(&hal.memory_allocations),
        }
    }
}
