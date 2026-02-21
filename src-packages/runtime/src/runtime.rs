use crate::output::*;
use crate::prelude::*;
use crate::runtime_graph::*;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use utils::ImageSize;
use variables::prelude::*;

#[derive(Debug)]
pub struct Runtime {
    context: RuntimeContextHandle,
    outputs: Vec<(Box<dyn Output>, RuntimeNodeId)>,
    // osc_manager
    // midi_manager
    last_render_time: f32,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO we shouldn't depend on the window like that
        let mut internal_variables = Blackboard::default();
        internal_variables.set(
            "delta_time".to_owned(),
            Variable {
                name: "Delta Time".to_owned(),
                content: Box::new(Float {
                    data: FloatData(0.0),
                    metadata: FloatMetadata::default(),
                }),
            },
        );
        internal_variables.set(
            "frame_index".to_owned(),
            Variable {
                name: "Frame Index".to_owned(),
                content: Box::new(Int {
                    data: IntData(0),
                    metadata: IntMetadata::default(),
                }),
            },
        );

        // Create wgpu context
        let wgpu_context = {
            pollster::block_on(WgpuContext::new(window, window_size)) // TODO instead of pollster, reuse the tokio runtime?
        };
        let output = WindowOutput::new(&wgpu_context);

        let (graph_desc, output_node_id) = {
            let mut graph_builder = RuntimeGraphDescBuilder::default();
            let output_node_id = graph_builder.add(RuntimeNodeDesc::Transparent);
            (graph_builder.build(), output_node_id)
        };

        let graph = RuntimeGraph::new(&wgpu_context, &graph_desc);
        let context = RuntimeContextHandle::new(
            Blackboard::default(),
            graph,
            internal_variables,
            wgpu_context,
        );

        Self {
            context,
            outputs: vec![(Box::new(output), output_node_id)],
            last_render_time: 0.,
        }
    }

    pub fn get_context(&self) -> RuntimeContextHandle {
        self.context.clone()
    }

    #[instrument]
    pub fn set_runtime_graph(&mut self, desc: &RuntimeGraphDesc, output_node_id: RuntimeNodeId) {
        self.outputs[0].1 = output_node_id;
        let mut graph = self.context.lock_graph_mut();
        let wgpu = self.context.lock_wgpu();
        *graph = RuntimeGraph::new(&wgpu, desc);
    }

    #[instrument]
    pub fn update(&mut self, preview_rect: &PreviewRect) {
        // TODO update() should not be called by the app, we should handle our own update loops to serve each output whenever it needs, maybe on different schedules
        let graph = self.context.lock_graph(); // It's okay to lock it here because it's a read lock so the nodes will also be able to acquire it without deadlocking

        for (output, node_id) in &mut self.outputs {
            let data = {
                let node = graph.get(node_id).unwrap();
                let node = node.lock().unwrap();
                node.execute(
                    &self.context,
                    ImageSize {
                        width: preview_rect.w as u32,
                        height: preview_rect.h as u32,
                    },
                )
            };

            let wgpu = self.context.lock_wgpu(); // Only lock here, after the node is done executing, because it might need to lock the wgpu context too
            let wgpu = &*wgpu;
            let data_texture = data.convert_to_gpu_texture_2d(wgpu);

            output.present(
                wgpu,
                preview_rect,
                data_texture.0.create_view(&Default::default()),
            );
        }
        drop(graph);
        // Must update time after rendering, because on the first frame time and delta time should be 0 (as per the ISF spec)
        self.update_time();
    }

    #[instrument]
    fn update_time(&mut self) {
        // TODO make a method on blackboard to access the content of a specific type
        let mut blackboard = self.context.lock_blackboard_mut();
        let mut internal_variables = self.context.lock_internal_variables_mut();

        let time_is_paused = blackboard
            .get_mut("/Coollab/time_is_paused")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Bool>()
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
                .downcast_mut::<Float>()
                .unwrap()
                .data
                .0 += 0.016; // TODO use real delta time
            internal_variables
                .get_mut("frame_index") // TODO how do we keep frame_index in sync with time? e.g. if users go back in time? Having both variables in the blackboard is annoying because then users have to change both via OSC. Maybe we cheat with frame_index and compute it as time / 0.016. Or we accept that frame_index is supposed to just be an "id" to differentiate each frame, and that it never resets when the time resets. Time-based shouldn't use frame_index anyways. I wonder what the use cases are for frame_index
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<Int>()
                .unwrap()
                .data
                .0 += 1; // TODO we should update it whenever we render, even if time is paused. And we should not reset it when recreating the Runtime, just like Time is not reset
        }
        let new_time = blackboard
            .get_mut("/Coollab/time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Float>()
            .unwrap()
            .data
            .0;
        internal_variables
            .get_mut("delta_time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<Float>()
            .unwrap()
            .data
            .0 = new_time - self.last_render_time;
        self.last_render_time = new_time;
    }
}

// struct RenderNodeDescriptor {
//     output_data: OutputData,
// }

// // TODO no need to specify color space on each render node, since it's the job of the compiler to ensure that conversions have been added where necessary.
// // We should only know the Color Space of the final output
// // NB: what happens for a "load image" node? the node should know / guess the color space of the loaded image, and then a "Convert to X" node is inserted, where X is hardcoded to be the color space we need in the next node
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
