// use std::collections::HashMap;
// use uuid::Uuid;

use std::path::PathBuf;
pub use wgpu::ShaderSource;

// TODO remove
pub struct UboLayoutDesc {
    pub size: u32,
    pub offsets: Vec<u32>,
}

pub struct RuntimeGraphDesc<'a> {
    pub fullscreen_pipeline: FullscreenPipelineDesc<'a>,
}

#[derive(Debug, Clone)]
pub struct FullscreenPipelineDesc<'a> {
    pub fragment_source: ShaderSource<'a>,
    pub entry_point: Option<&'a str>,
    pub bind_groups: Vec<BindGroupDesc>,
}

#[derive(Debug, Clone)]
pub struct BindGroupDesc {
    pub index: u32,
    pub content: BindGroupContentDesc,
}

#[derive(Debug, Clone)]
pub enum BindGroupContentDesc {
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

// Use uuids for a mapping between descriptors and the actual objecsts, this way the compiler can assign the same uuid ot a piepline desc
// if it hasn't changed between the old and new render graph, and so the runtime will know it doesn't need to
// regenerate the pipeline

// struct RenderGraphDescriptor {
//     output: Uuid,
//     nodes: HashMap<Uuid, RenderNodeDescriptor>,
// }

// enum OutputData {
//     Texture2D,
//     Texture1D,
//     Buffer,
// }

// enum Generator<'a> {
//     FullscreenPipeline { source_code: wgpu::ShaderSource<'a> },
// }

// struct RenderNodeDescriptor {
//     output_data: OutputData,
// }

// // trait RenderNode {}

// // TODO no need to specify color space on each render node, since it's the job of the compiler to ensure that conversions have been added where necessary.
// // We should only know the Color Space of the final output
// // NB: what happens for a "load image" node? the node should know / guess the color space of the loaded image, and then a "Convert to X" node is inserted, where X is hardcoded to be the color space we need in the next node
// // The "load image" node should have an option to choose if we hot reload or not. By default it should be "Only in Preview", so that when exporting a final project we don't spend time checking
// // Maybe the compiler could have an option to bake images into the project, so that instead of having a "load image" node we can read bytes embedded in the project file. This makes it easier to share the project, as it's just a single file without dependencies.
// fn test() {

//     // let render_node = RenderNode{
//     //     output_data: Texture2D{
//     //         color_space: sRGB,
//     //         alpha_space: None,
//     //         storage: u8,
//     //     },
//     //     generator: FullscreenPipeline{
//     //         source_code: r#"
//     // void main(uv)
//     // {
//     //     return vec3(uv, 0.);
//     // }
//     //         "#
//     //     }
//     // }
// }
