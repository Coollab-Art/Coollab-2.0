// use std::collections::HashMap;
// use uuid::Uuid;

pub use wgpu::ShaderSource;

#[derive(Clone)]
pub struct FullscreenPipeline<'a> {
    pub fragment_source: wgpu::ShaderSource<'a>,
    pub entry_point: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct UboLayout {
    pub size: u32,
    pub offsets: Vec<u32>,
}

pub struct RuntimeGraph<'a> {
    pub fullscreen_pipeline: FullscreenPipeline<'a>,
    pub variable_ids: Vec<String>,
    pub internal_variable_ids: Vec<String>, // TODO IDs should be int not string
    // TODO Need to describe layout: what type of buffers, which group / binding, which var from the Blackboard (or from the previously computed values)
    pub ubo_layout: UboLayout,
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
