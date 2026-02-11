mod bind_group;
mod fullscreen_pipeline;
mod image_exporter;
mod output;
mod runtime;
mod scene;
mod scene_dummy;
mod scene_isf;
mod texture_blitter;
pub mod variables; // TODO move variables to its own package, outside of Runtime
mod wgpu_context; // TODO should be private? and owned by the Runtime? Probably not because it is used to create both a Runtime and an ImageExporter

pub use bind_group::{
    BindGroupDataDesc, BindGroupDesc, Texture2DSourceDesc, UniformDesc, UniformSourceDesc,
};
pub use fullscreen_pipeline::{FullscreenPipelineDesc, ShaderSource};
pub use image_exporter::{ImageExporter, ImageExtension, ImageFormat};
pub use output::{Output, PreviewRect};
pub use runtime::Runtime;
pub use scene_dummy::DummyScene; // TODO should only expose the Desc?
pub use scene_dummy::DummySceneDesc;
pub use scene_isf::IsfScene; // TODO should only expose the Desc?
pub use scene_isf::IsfSceneDesc;
pub use variables::*;
pub use wgpu_context::WgpuContext;
