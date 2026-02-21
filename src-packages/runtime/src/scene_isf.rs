use crate::prelude::*;
use crate::render_targets_library::RenderTargetDesc;
use crate::{
    UniformSourceDesc,
    bind_group::BindGroupData,
    fullscreen_pipeline::{FullscreenPipeline, FullscreenPipelineDesc},
    scene::Scene,
    variables::{self, Blackboard, Variable},
};

// ----------------
// Desc
// ----------------

// pub struct GpuSceneDesc {
//     pub render_targets: Vec<(Uuid, RenderTargetDesc)>,
//     pub bind_group_layouts: Vec<(Uuid, BindGroupLayoutDesc)>,
//     pub bind_groups: Vec<(Uuid, BindGroupDesc)>,
//     pub render_pipelines: Vec<(Uuid, RenderPipelineDesc)>,
//     pub passes: Vec<RenderPassDesc>,
// }

// pub struct RenderPassDesc {
//     pub render_pipeline: Uuid,
//     pub render_target: Uuid, // TODO if this is a double buffered render target, after rendering to it we can swap the two textures
//     pub bind_groups: Vec<Uuid>, // NB: this is the responsibility of the compiler to ensure that the bind_groups layouts match what the pipeline expects, and that the pipeline is configured to render to a texture with the format of
// }

// pub struct GpuScene {
//     pub render_targets: HashMap<Uuid, RenderTarget>,
//     pub bind_groups: HashMap<Uuid, BindGroup>,
//     pub render_pipelines: HashMap<Uuid, RenderPipeline>,
//     pub passes: HashMap<RenderPassDesc>,
// }

// impl GpuScene {
//     pub fn new(desc: &GpuSceneDesc) -> Self {
//         // First create the render targets

//         // Then create the bind group layouts, as bind_groups and pipelines need the layouts to be created

//         // Then create the Render Pass (which is just a copy of its descriptor since there is no GPU object attached to it ?)
//     }
// }

// pub enum IsfRenderTargetDesc {
//     Persistent {
//         // Always needs to be double buffered because we might read and write to the same TARGET in one pass
//         render_target1: Uuid,
//         render_target2: Uuid,
//         read_from_1: bool,
//     },
//     NonPersistent {
//         render_target: Uuid,
//     },
// }

// ----------------
// Runtime
// ----------------

impl Scene for IsfScene {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        runtime_internal_variables: &Blackboard,
        w: u32,
        h: u32,
    ) {
        self.update_output_texture_ifn(ctx, w, h);
        self.update_buffer_data(
            ctx,
            blackboard,
            runtime_internal_variables,
            glam::vec2(w as f32, h as f32),
        );

        // let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        //     label: Some("IsfScene"),
        //     color_attachments: &[Some(wgpu::RenderPassColorAttachment {
        //         depth_slice: None,
        //         view: &self.get_output_texture_view(),
        //         resolve_target: None,
        //         ops: wgpu::Operations {
        //             load: wgpu::LoadOp::Clear(wgpu::Color {
        //                 r: 0.,
        //                 g: 0.,
        //                 b: 0.,
        //                 a: 0.,
        //             }),
        //             store: wgpu::StoreOp::Store,
        //         },
        //     })],
        //     depth_stencil_attachment: None,
        //     timestamp_writes: None,
        //     occlusion_query_set: None,
        // });

        // self.fullscreen_pipeline.render(&mut rpass);
    }

    fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.output_texture
            .as_ref()
            .unwrap()
            .create_view(&Default::default()) // TODO shouldn't recreate the view all the time. The perf cost is small, but still
    }
}
