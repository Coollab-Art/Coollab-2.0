use crate::prelude::*;
use std::collections::HashMap;

// TODO(GPU) cache bind groups across frames when inputs haven't changed

/// `node_to_slot` maps each upstream `RuntimeNodeIndex` to its slot in the
/// `inputs` slice (precomputed once at `RtnRenderPass::new`, so resolution is
/// O(1) per bind-group entry instead of an O(N) scan). See
/// `84-Pure Node Inputs.md`.
pub fn make_bind_group(
    ctx: &mut ExecutionContext,
    layout: &wgpu::BindGroupLayout,
    desc: &BindGroupDesc,
    inputs: &[&VersionedData],
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
) -> Result<wgpu::BindGroup> {
    // Phase 1: Resolve all textures to PooledTexture (needs &mut ctx for lazy CPU->GPU conversion)
    let resolved_textures = resolve_textures(ctx, desc, inputs, node_to_slot)?;

    // Phase 2: Build bind group entries. Samplers are reused across frames via
    // SamplerCache; per-texture size UBOs are owned by the PooledTexture itself.
    let mut bind_group_entries: Vec<wgpu::BindGroupEntry> = Vec::new();
    let mut texture_views: Vec<wgpu::TextureView> = Vec::new();
    let mut samplers: Vec<Arc<wgpu::Sampler>> = Vec::new();
    let mut size_buffers: Vec<wgpu::Buffer> = Vec::new();

    let texture_descs: Vec<_> = desc
        .entries
        .iter()
        .filter_map(|e| match e {
            BindGroupEntryDesc::Texture2d(tex_desc) => Some(tex_desc),
            _ => None,
        })
        .collect();
    for (texture, tex_desc) in resolved_textures.iter().zip(texture_descs.iter()) {
        texture_views.push(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        samplers.push(
            ctx.sampler_cache
                .get_or_create(&ctx.wgpu.device, tex_desc.filter),
        );
        size_buffers.push(texture.size_uniform_buffer(&ctx.wgpu.device));
    }

    let mut binding = 0u32;
    let mut texture_index = 0usize;
    for entry_desc in &desc.entries {
        match entry_desc {
            BindGroupEntryDesc::UniformBuffer(source) => {
                let buffer = lookup_uniform_buffer(inputs, node_to_slot, source)?;
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                });
                binding += 1;
            }
            BindGroupEntryDesc::Texture2d(_) => {
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(&texture_views[texture_index]),
                });
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding: binding + 1,
                    resource: wgpu::BindingResource::Sampler(&samplers[texture_index]),
                });
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding: binding + 2,
                    resource: size_buffers[texture_index].as_entire_binding(),
                });
                texture_index += 1;
                binding += 3;
            }
        }
    }

    let bind_group = ctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            layout,
            entries: &bind_group_entries,
            label: None,
        });

    Ok(bind_group)
}

fn resolve_textures(
    ctx: &mut ExecutionContext,
    desc: &BindGroupDesc,
    inputs: &[&VersionedData],
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
) -> Result<Vec<PooledTexture>> {
    let mut textures = Vec::new();
    for entry in &desc.entries {
        if let BindGroupEntryDesc::Texture2d(tex_desc) = entry {
            let texture = resolve_texture_source(ctx, &tex_desc.source, inputs, node_to_slot)?;
            textures.push(texture);
        }
    }
    Ok(textures)
}

fn resolve_texture_source(
    ctx: &mut ExecutionContext,
    source: &DataSource,
    inputs: &[&VersionedData],
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
) -> Result<PooledTexture> {
    match source {
        DataSource::NodeOutput(index) => {
            // Each arm clones (Arc-shallow) to own the value before any &mut ctx access.
            match &lookup_input(inputs, node_to_slot, index)?.data {
                Data::Image(image_data) => {
                    image_data.clone().as_gpu_texture(&mut ctx.texture_context())
                }
                Data::MultiChannelBuffer(buffer_data) => {
                    buffer_data.clone().as_gpu_texture(ctx.wgpu, ctx.texture_pool)
                }
                other => Err(format!(
                    "Texture2D bind group expects an Image or MultiChannelBuffer node output, got {other:?} for node {index:?}"
                )
                .into()),
            }
        }
        DataSource::PingPongRead { resource_index } => {
            let cached = ctx
                .resource_store
                .ping_pong(resource_index)?
                .read_texture()
                .cloned();
            match cached {
                Some(texture) => Ok(texture),
                // First frame: not yet written to. Use a transparent placeholder texture
                None => ctx
                    .image_library
                    .get_flat_color(0., 0., 0., 0.)
                    .as_gpu_texture(&mut ctx.texture_context()),
            }
        }
        DataSource::FlatColor { r, g, b, a } => ctx
            .image_library
            .get_flat_color(*r, *g, *b, *a)
            .as_gpu_texture(&mut ctx.texture_context()),
        DataSource::InputPin { pin_index } => {
            // Unreachable: `finalize_for_runtime` rewrites every InputPin
            // (to NodeOutput -> RtnGraphInput, or magenta). See `84-Pure Node Inputs.md`.
            Err(format!(
                "DataSource::InputPin {{ pin_index: {pin_index} }} survived into the runtime - did the desc skip finalize_for_runtime?"
            )
            .into())
        }
        DataSource::Constant(value) => Err(format!(
            "Texture2D bind group source resolved to a constant value ({value:?}); a texture pin cannot be a CPU value (compiler bug)"
        )
        .into()),
        DataSource::Variable(id) => Err(format!(
            "Texture2D bind group source resolved to variable '{id}'; a texture pin cannot be a CPU value (compiler bug)"
        )
        .into()),
    }
}

/// Slot of an upstream node in the gathered `inputs` slice. Shared by bind-group
/// resolution and `RtnRenderPass::version`.
pub fn slot_for_node(
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
    index: &RuntimeNodeIndex,
) -> Result<usize> {
    node_to_slot.get(index).copied().ok_or_else(|| {
        format!(
            "Node {index:?} not found in render pass input_nodes (compiler/runtime invariant violated)"
        )
        .into()
    })
}

fn lookup_input<'a>(
    inputs: &[&'a VersionedData],
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
    index: &RuntimeNodeIndex,
) -> Result<&'a VersionedData> {
    let slot = slot_for_node(node_to_slot, index)?;
    inputs
        .get(slot)
        .copied()
        .ok_or_else(|| format!("inputs has no entry at slot {slot} for node {index:?}").into())
}

fn lookup_uniform_buffer<'a>(
    inputs: &[&'a VersionedData],
    node_to_slot: &HashMap<RuntimeNodeIndex, usize>,
    source: &DataSource,
) -> Result<&'a wgpu::Buffer> {
    let DataSource::NodeOutput(node_index) = source else {
        return Err(format!(
            "Uniform buffer bind-group entry source is {source:?}; expected a node output (compiler bug)"
        )
        .into());
    };
    let entry = lookup_input(inputs, node_to_slot, node_index)?;
    let Data::UniformBuffer(uniform_buffer_data) = &entry.data else {
        return Err(
            format!("Uniform buffer node {node_index:?} output is not a UniformBuffer").into(),
        );
    };
    Ok(&uniform_buffer_data.buffer)
}
