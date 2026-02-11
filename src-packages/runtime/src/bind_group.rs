use std::path::PathBuf;

// ----------------
// Desc
// ----------------

#[derive(Debug, Clone)]
pub struct BindGroupDesc {
    pub index: u32,
    pub content: BindGroupDataDesc,
}

#[derive(Debug, Clone)]
pub enum BindGroupDataDesc {
    UniformBuffer {
        size: u32,
        uniforms: Vec<UniformDesc>,
    },
    Texture2D {
        source: Texture2DSourceDesc,
    }, // TODO flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}

#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Offset inside the buffer to send to the GPU
    pub offset: u32,
    pub source: UniformSourceDesc,
}

#[derive(Debug, Clone)]
pub enum UniformSourceDesc {
    BlackboardVariable { id: String },
    RuntimeInternalVariable { id: String }, // TODO IDs should be int not string
    SceneInternalVariable { id: String },   // TODO IDs should be int not string
    RenderSize,
}

#[derive(Debug, Clone)]
pub enum Texture2DSourceDesc {
    ImportFile { path: PathBuf },
}

// ----------------
// Runtime
// ----------------

pub enum BindGroupData {
    UniformBuffer {
        buffer: wgpu::Buffer,
        sources: Vec<UniformDesc>,
    },
    Texture2D {
        // NB: These variables don't need to be used, they are just here to keep the resources alive
        _texture: wgpu::Texture,
        _sampler: wgpu::Sampler, // TODO don't store it here, but in a SamplerLibrary
        _view: wgpu::TextureView,
        _uniform_buffer: wgpu::Buffer, // To store width and height
    },
}
