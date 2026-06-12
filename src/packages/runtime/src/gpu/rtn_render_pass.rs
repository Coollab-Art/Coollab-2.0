use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::gpu::texture_pool::{max_mip_levels, TextureSpec};
use crate::gpu::{bind_group::*, render_pipeline::*};
use crate::prelude::*;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug)]
pub struct RtnRenderPass {
    label: String,
    pipeline: wgpu::RenderPipeline,
    bind_group_layouts: Vec<wgpu::BindGroupLayout>,
    vertex_count: u32,
    bind_groups_desc: Vec<BindGroupDesc>,
    /// Maps each upstream `RuntimeNodeIndex` to its slot in the gathered
    /// `inputs` slice. Precomputed from the desc's ordered, deduplicated
    /// `input_nodes()` so bind-group / version resolution is O(1) instead of
    /// an O(N) scan. See `84-Pure Node Inputs.md`.
    node_to_slot: HashMap<RuntimeNodeIndex, usize>,
    output_target: OutputTargetDesc,
    output_format: wgpu::TextureFormat,
    output_size_evaluator: RenderSizeEvaluator,
}

impl RtnRenderPass {
    pub fn new(ctx: &WgpuContext, desc: &RtnRenderPassDesc) -> Result<Self> {
        let default = "RenderPass";
        let (pipeline, bind_group_layouts) =
            make_render_pipeline(ctx, &desc.output_format, &desc.pipeline)?;
        let node_to_slot = desc
            .input_nodes()
            .into_iter()
            .enumerate()
            .map(|(slot, node)| (node, slot))
            .collect();
        Ok(Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default.to_owned(),
            },
            pipeline,
            bind_group_layouts,
            vertex_count: desc.pipeline.vertex_count,
            bind_groups_desc: desc.bind_groups.clone(),
            node_to_slot,
            output_target: desc.output_target.clone(),
            output_format: desc.output_format,
            output_size_evaluator: RenderSizeEvaluator::new(&desc.output_size)?,
        })
    }

    fn render(
        &self,
        inputs: &[&VersionedData],
        ctx: &mut ExecutionContext,
    ) -> Result<PooledTexture> {
        // 1. Create all bind groups FIRST.
        // IMPORTANT: This must happen BEFORE acquiring the write texture for PingPongWrite targets.
        // Bind groups for PingPongRead call read_texture() which returns the pre-swap read side
        // (last frame's data). If we acquired the write texture first, the swap would have already
        // happened and read_texture() would return the wrong data.
        let bind_groups: Vec<wgpu::BindGroup> = self
            .bind_groups_desc
            .iter()
            .zip(self.bind_group_layouts.iter())
            .map(|(desc, layout)| make_bind_group(ctx, layout, desc, inputs, &self.node_to_slot))
            .collect::<Result<_>>()?;

        // 2. THEN acquire the render target (PingPongWrite swaps the ping-pong here)
        let pass_size = self
            .output_size_evaluator
            .evaluate(ctx.render_size, ctx.variables)?;
        let texture = match &self.output_target {
            OutputTargetDesc::TransientTexture => ctx.texture_pool.acquire(
                &ctx.wgpu.device,
                &TextureSpec {
                    size: pass_size,
                    format: self.output_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    mip_level_count: max_mip_levels(pass_size),
                },
            ),
            OutputTargetDesc::PingPongWrite { resource_index } => ctx
                .resource_store
                .ping_pong_mut(resource_index)?
                .acquire_for_write_and_swap_textures(&ctx.wgpu.device, ctx.texture_pool, pass_size),
        };

        // 3. Render pass + mipmap generation
        {
            let encoder = ctx.encoder.as_mut().expect(
                "GPU node executed without an encoder. The runtime should create one before executing GPU nodes.",
            );
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&self.label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &texture.create_view(&wgpu::TextureViewDescriptor {
                        // Render attachment must target exactly one mip level
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    }),
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            // Important to clear, since the texture is coming from a pool and might contain unknown data
                            r: 0.,
                            g: 0.,
                            b: 0.,
                            a: 0.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&self.pipeline);
            for (index, bind_group) in bind_groups.iter().enumerate() {
                render_pass.set_bind_group(index as u32, bind_group, &[]);
            }
            render_pass.draw(0..self.vertex_count, 0..1);
        }
        // Generate mipmaps so downstream passes that sample this texture get proper filtering
        ctx.generate_mipmaps(&texture)?;

        Ok(texture)
    }
}

impl RuntimeNode for RtnRenderPass {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, inputs: &[&VersionedData], ctx: &mut ExecutionContext) -> Result<Data> {
        let texture = self.render(inputs, ctx)?;
        let ownership = match &self.output_target {
            OutputTargetDesc::TransientTexture => DataOwnership::WontChange,
            OutputTargetDesc::PingPongWrite { .. } => DataOwnership::MightChange,
        };
        // TODO(GPU) color space should come from the descriptor, not be hardcoded, once we have per-node color space tracking (see `59-Surface Color Space Handling.md`)
        Ok(Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::Srgb,
            ownership,
        )))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, inputs: &[&VersionedData], ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_render_size_dependencies(&self.output_size_evaluator, &mut hasher);
        // Hash each upstream's version. `inputs` is in gather order; map each
        // bind-group reference's `RuntimeNodeIndex` to its slot via `node_to_slot`.
        for bind_group in &self.bind_groups_desc {
            for entry in &bind_group.entries {
                let source = match entry {
                    BindGroupEntryDesc::UniformBuffer(source) => source,
                    BindGroupEntryDesc::Texture2d(desc) => &desc.source,
                };
                match source {
                    DataSource::NodeOutput(index) => {
                        let slot = slot_for_node(&self.node_to_slot, index)?;
                        inputs[slot].version.hash(&mut hasher);
                    }
                    DataSource::PingPongRead { resource_index } => {
                        ctx.resource_version(resource_index)?.hash(&mut hasher);
                    }
                    DataSource::FlatColor { .. } => {
                        // Never changes - no contribution to the hash
                    }
                    DataSource::Variable(id) => {
                        ctx.variable_hash(id).hash(&mut hasher);
                    }
                    DataSource::Constant(value) => {
                        // A bind-group constant (e.g. a flat color baked as a value)
                        // never changes; hash its debug form once for stability.
                        format!("{value:?}").hash(&mut hasher);
                    }
                    DataSource::InputPin { pin_index } => {
                        // Unreachable: linker rewrites InputPin (to NodeOutput -> RtnGraphInput, or magenta).
                        return Err(format!(
                            "RtnRenderPass::version saw InputPin {{ pin_index: {pin_index} }} - did this desc bypass finalize_for_runtime?",
                        )
                        .into());
                    }
                }
            }
        }
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
