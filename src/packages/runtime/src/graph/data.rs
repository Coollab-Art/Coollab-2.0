use crate::audio::MultiChannelBufferData;
use crate::image_data::ImageData;
use crate::index_buffer_data::IndexBufferData;
use crate::vertex_buffer_data::VertexBufferData;
use std::sync::Arc;
use values::prelude::Value;

/// Whether this data might be modified in the future.
/// Used e.g. by Feedback nodes to decide whether to hold or blit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataOwnership {
    /// This data has already been produced and will/should never be modified again. It's safe to keep that handle and read from it at any time
    WontChange,
    /// This data might be modified again on the next frame. If you want to read from it on the next frame, you should make a deep copy
    MightChange,
}

/// The universal data type that flows between operations.
/// Most variants are cheap to clone (images and buffers are
/// `Arc`-backed); the exception is `Value::String` / `Value::Path`, whose clone
/// heap-allocates - acceptable in practice since these are typically small (might need to optimize later if it's a problem).
/// See `85-IrGraph and OpList.md`.
#[derive(Clone, Debug)]
pub enum Data {
    Value(Value),
    Image(ImageData),
    UniformBuffer(UniformBufferData),
    Buffer(Arc<Vec<f32>>), // TODO rename as AudioBuffer ?
    MultiChannelBuffer(MultiChannelBufferData),
    Shader(Arc<CompiledShader>),
    RenderPipeline(Arc<RenderPipelineData>),
    BindGroupLayout(BindGroupLayoutData),
    BindGroup(BindGroupData),
    VertexBuffer(VertexBufferData),
    IndexBuffer(IndexBufferData),
    ColorAttachment(ColorAttachmentData),
    DepthStencilAttachment(DepthStencilAttachmentData),
}

#[derive(Clone, Debug)]
pub struct BindGroupLayoutData {
    pub layout: wgpu::BindGroupLayout,
}

#[derive(Clone, Debug)]
pub struct BindGroupData {
    pub bind_group: wgpu::BindGroup,
}

/// A `wgpu::Buffer` produced by `OpUniformBuffer`. The buffer handle is
/// cheap to clone (Arc internally) so downstream render-pass nodes can bind
/// it without copying.
#[derive(Clone, Debug)]
pub struct UniformBufferData {
    pub buffer: wgpu::Buffer,
}

/// One compiled shader stage produced by `OpShaderModule`. `entry_point` is the
/// name the pipeline links against.
#[derive(Clone, Debug)]
pub struct CompiledShader {
    pub module: wgpu::ShaderModule,
    pub entry_point: String,
}

/// A linked render pipeline produced by `OpRenderPipeline`. Carries the output
/// format so `OpRenderPass` allocates its target texture to match.
#[derive(Clone, Debug)]
pub struct RenderPipelineData {
    pub pipeline: wgpu::RenderPipeline,
    pub color_targets: Vec<wgpu::ColorTargetState>,
}

#[derive(Clone, Debug)]
pub struct ColorAttachmentData {
    pub image: ImageData,
    pub ops: wgpu::Operations<wgpu::Color>,
}

#[derive(Clone, Debug)]
pub struct DepthStencilAttachmentData {
    pub image: ImageData,
    pub depth_ops: wgpu::Operations<f32>,
}

#[derive(Clone, Debug)]
pub struct VersionedData {
    pub data: Data,
    pub version: u64,
}
