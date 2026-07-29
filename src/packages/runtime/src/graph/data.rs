use crate::audio::MultiChannelBufferData;
use crate::image_data::ImageData;
use std::sync::{Arc, Mutex};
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
    Buffer(Arc<Vec<f32>>),
    MultiChannelBuffer(MultiChannelBufferData),
    Shader(Arc<CompiledShader>),
    RenderPipeline(Arc<RenderPipelineData>),
    
    // --- Text Pipeline Types ---
    FontSystem(Arc<Mutex<cosmic_text::FontSystem>>),
    TextLayout(Arc<TextLayoutData>),
    GlyphAtlas(Arc<GlyphAtlasData>),
}

#[derive(Clone, Debug)]
pub struct TextLayoutData {
    pub glyphs: Vec<TextGlyph>,
    pub size: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct TextGlyph {
    pub physical_x: f32,
    pub physical_y: f32,
    /// The Y position of the top of this glyph's line (from `LayoutRun::line_y`).
    /// Stored separately from `physical_y` to avoid changing the `cache_key`
    /// (which encodes sub-pixel offsets derived from the y passed to `physical()`).
    pub line_y: f32,
    pub cache_key: cosmic_text::CacheKey,
    pub color_opt: Option<cosmic_text::Color>,
    // Animation properties mapped from RichChar
    pub translation: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct GlyphAtlasData {
    pub image: ImageData,
    pub glyph_infos: std::collections::HashMap<cosmic_text::CacheKey, GlyphInfo>,
}

#[derive(Clone, Debug)]
pub struct GlyphInfo {
    pub uv: [f32; 4],
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

/// A `wgpu::Buffer` produced by `OpUniformBuffer`. The buffer handle is
/// cheap to clone (Arc internally) so downstream render-pass nodes can bind
/// it without copying.
#[derive(Clone, Debug)]
pub struct UniformBufferData {
    pub buffer: wgpu::Buffer,
}

/// One compiled shader stage produced by `OpMakeShader`. `entry_point` is the
/// name the pipeline links against (resolved from the node's pin).
#[derive(Clone, Debug)]
pub struct CompiledShader {
    pub module: wgpu::ShaderModule,
    pub entry_point: String,
}

/// A linked render pipeline produced by `OpMakeRenderPipeline`. Owns the
/// bind-group layouts the pipeline was built with so `OpRenderPass` reuses the
/// same objects to create its bind groups - one source of truth, no drift.
#[derive(Clone, Debug)]
pub struct RenderPipelineData {
    pub pipeline: wgpu::RenderPipeline,
    pub bind_group_layouts: Vec<wgpu::BindGroupLayout>,
    pub output_format: wgpu::TextureFormat,
}

#[derive(Clone, Debug)]
pub struct VersionedData {
    pub data: Data,
    pub version: u64,
}
