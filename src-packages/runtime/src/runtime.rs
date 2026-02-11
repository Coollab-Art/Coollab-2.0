use crate::scene::{Scene};
use crate::scene_dummy::DummyScene;
use crate::variables;
use crate::variables::{blackboard::Blackboard, variable::Variable};
use crate::wgpu_context::WgpuContext;

pub struct Runtime {
    main_scene: Box<dyn Scene>, // TODO should be a mapping of Scenes to Output
    last_render_time: f32,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data
}

impl Default for Runtime {
    fn default() -> Self {
        let mut internal_variables = Blackboard::default();
        internal_variables.set(
            "delta_time".to_owned(),
            Variable {
                name: "Delta Time".to_owned(),
                content: Box::new(variables::Float {
                    data: variables::FloatData(0.0),
                    metadata: variables::FloatMetadata::default(),
                }),
            },
        );
        Self {
            main_scene: Box::new(DummyScene::default()),
            last_render_time: 0.,
            internal_variables,
        }
    }
}

impl Runtime {
    // pub fn set_main_scene(&mut self, scene_desc: impl SceneDesc) {
    //     self.main_scene = Box::new(scene_desc.make_scene());
    // }
    pub fn set_main_scene(&mut self, scene: Box<dyn Scene>) {
        self.main_scene = scene;
    }

    pub fn on_frame_begin(&mut self, blackboard: &mut Blackboard) {}
    pub fn on_frame_end(&mut self, blackboard: &mut Blackboard) {
        // Must update time after rendering, because on the first frame time, delta time should be 0 (as per! the ISF spec)
        // TODO make a method on blackboard to access the content of a specific type
        let time_is_paused = blackboard
            .get_mut("/Coollab/time_is_paused")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Bool>()
            .unwrap()
            .data
            .0
            != 0;
        if !time_is_paused {
            blackboard
                .get_mut("/Coollab/time")
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<variables::Float>()
                .unwrap()
                .data
                .0 += 0.016; // TODO use real delta time
        }
        let new_time = blackboard
            .get_mut("/Coollab/time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Float>()
            .unwrap()
            .data
            .0;
        self.internal_variables
            .get_mut("delta_time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Float>()
            .unwrap()
            .data
            .0 = new_time - self.last_render_time;
        self.last_render_time = new_time;
    }

    pub fn render(
        &mut self, // mut because we render to an internal texture
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        w: u32,
        h: u32,
    ) {
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Runtime::render()"),
            });
        self.main_scene.render(
            &mut encoder,
            ctx,
            blackboard,
            &self.internal_variables,
            w,
            h,
        );
        ctx.queue.submit([encoder.finish()]);
    }

    pub fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.main_scene.get_output_texture_view()
    }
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
