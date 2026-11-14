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
    /// Every count and byte total, named: what a soak watches for growth.
    pub fn gauges(&self) -> Vec<(&'static str, u64)> {
        let gpu = &self.gpu;
        let cache = &self.cache;
        vec![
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
    /// What the allocations use. `None`, as `reserved_bytes`, on a backend
    /// that does not sub-allocate.
    pub allocated_bytes: Option<u64>,
    /// What the blocks the allocations live in reserve: fragmentation shows
    /// as the gap with `allocated_bytes`.
    pub reserved_bytes: Option<u64>,
}

impl GpuResourceReport {
    pub(crate) fn of(device: &wgpu::Device) -> Self {
        let hal = device.get_internal_counters().hal;
        // A count below zero would be wgpu's own bookkeeping gone wrong:
        // there is nothing truer to show for it than none.
        let count =
            |counter: &wgpu::wgt::InternalCounter| u64::try_from(counter.read()).unwrap_or(0);
        let allocator = device.generate_allocator_report();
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
            allocated_bytes: allocator
                .as_ref()
                .map(|report| report.total_allocated_bytes),
            reserved_bytes: allocator.as_ref().map(|report| report.total_reserved_bytes),
        }
    }
}
