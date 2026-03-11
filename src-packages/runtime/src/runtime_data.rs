use crate::image_data::ImageData;

/// Whether this data might be modified in the future.
/// Used e.g. by Feedback nodes to decide whether to hold or blit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataOwnership {
    /// This data has already been produced and will/should never be modified again. It's safe to keep that handle and read from it at any time
    WontChange,
    /// This data might be modified again on the next frame. If you want to read from it on the next frame, you should make a deep copy
    MightChange,
}

/// Always cheap to copy, uses Arc or similar mechanisms internally
#[derive(Clone, Debug)]
pub enum RuntimeData {
    Image(ImageData),
    UniformBuffer(UniformBufferData),
    // GpuTexture1d(GpuTexture1d), // TODO specify color space
    // GpuBuffer,
    // CpuBuffer,
}

#[derive(Clone, Debug)]
pub struct UniformBufferData {
    pub buffer: wgpu::Buffer,
}

/// A node's output paired with its version number.
/// Used both for per-frame node_outputs and persistent node_caches.
#[derive(Clone, Debug)]
pub struct NodeOutput {
    pub data: RuntimeData,
    pub version: u64,
}
