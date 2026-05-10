use crate::image_data::ImageData;
use crate::multi_channel_buffer_data::MultiChannelBufferData;

/// Whether this data might be modified in the future.
/// Used e.g. by Feedback nodes to decide whether to hold or blit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataOwnership {
    /// This data has already been produced and will/should never be modified again. It's safe to keep that handle and read from it at any time
    WontChange,
    /// This data might be modified again on the next frame. If you want to read from it on the next frame, you should make a deep copy
    MightChange,
}

/// One node's output. Whatever a node produces in `execute()` becomes a
/// `RuntimeData` cached against its `version`, then read by downstream nodes
/// via `node_outputs`.
// TODO(Runtime) Image and UniformBuffer are cheap to clone (Arc internally), but Buffer and MultiChannelBuffer are not. Consider wrapping them in Arc if cloning becomes a problem.
#[derive(Clone, Debug)]
pub enum RuntimeData {
    Image(ImageData),
    UniformBuffer(UniformBufferData),
    Buffer(Vec<f32>),
    MultiChannelBuffer(MultiChannelBufferData),
    /// See `61-Volume Node and FloatNumber.md`.
    FloatNumber(f32),
}

/// A `wgpu::Buffer` produced by `RtnUniformBuffer`. The buffer handle is
/// cheap to clone (Arc internally) so downstream render-pass nodes can bind
/// it without copying.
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
