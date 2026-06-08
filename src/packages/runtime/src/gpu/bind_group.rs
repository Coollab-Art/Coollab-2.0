use crate::prelude::*;

// TODO(GPU) cache bind groups across frames when inputs haven't changed

/// `inputs[i]` is the value for the upstream node `input_nodes[i]` (parallel
/// slices, deduplicated in declaration order). Bind-group entries that
/// reference a `RuntimeNodeIndex` resolve to the matching slot. See
/// `84-Pure Node Inputs.md`.
pub fn make_bind_group(
    ctx: &mut ExecutionContext,
    layout: &wgpu::BindGroupLayout,
    desc: &BindGroupDesc,
    inputs: &[&VersionedRuntimeData],
    input_nodes: &[RuntimeNodeIndex],
) -> Result<wgpu::BindGroup> {
    // Phase 1: Resolve all textures to PooledTexture (needs &mut ctx for lazy CPU->GPU conversion)
    let resolved_textures = resolve_textures(ctx, desc, inputs, input_nodes)?;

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
            BindGroupEntryDesc::UniformBuffer { node_index } => {
                let buffer = lookup_uniform_buffer(inputs, input_nodes, node_index)?;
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
    inputs: &[&VersionedRuntimeData],
    input_nodes: &[RuntimeNodeIndex],
) -> Result<Vec<PooledTexture>> {
    let mut textures = Vec::new();
    for entry in &desc.entries {
        if let BindGroupEntryDesc::Texture2d(tex_desc) = entry {
            let texture = resolve_texture_source(ctx, &tex_desc.source, inputs, input_nodes)?;
            textures.push(texture);
        }
    }
    Ok(textures)
}

fn resolve_texture_source(
    ctx: &mut ExecutionContext,
    source: &Texture2dSourceDesc,
    inputs: &[&VersionedRuntimeData],
    input_nodes: &[RuntimeNodeIndex],
) -> Result<PooledTexture> {
    match source {
        Texture2dSourceDesc::RuntimeNode { index } => {
            // Each arm clones (Arc-shallow) to own the value before any &mut ctx access.
            match &lookup_input(inputs, input_nodes, index)?.data {
                RuntimeData::Image(image_data) => {
                    image_data.clone().as_gpu_texture(&mut ctx.texture_context())
                }
                RuntimeData::MultiChannelBuffer(buffer_data) => {
                    buffer_data.clone().as_gpu_texture(ctx.wgpu, ctx.texture_pool)
                }
                other => Err(format!(
                    "Texture2D bind group expects an Image or MultiChannelBuffer node output, got {other:?} for node {index:?}"
                )
                .into()),
            }
        }
        Texture2dSourceDesc::PingPongRead { resource_index } => {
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
        Texture2dSourceDesc::FlatColor { r, g, b, a } => ctx
            .image_library
            .get_flat_color(*r, *g, *b, *a)
            .as_gpu_texture(&mut ctx.texture_context()),
        Texture2dSourceDesc::InputPin { pin_index } => {
            // Unreachable: `finalize_for_runtime` rewrites every InputPin
            // (to RuntimeNode -> RtnGraphInput, or magenta). See `84-Pure Node Inputs.md`.
            Err(format!(
                "Texture2dSourceDesc::InputPin {{ pin_index: {pin_index} }} survived into the runtime - did the desc skip finalize_for_runtime?"
            )
            .into())
        }
    }
}

fn lookup_input<'a>(
    inputs: &[&'a VersionedRuntimeData],
    input_nodes: &[RuntimeNodeIndex],
    index: &RuntimeNodeIndex,
) -> Result<&'a VersionedRuntimeData> {
    let slot = input_nodes
        .iter()
        .position(|n| n == index)
        .ok_or_else(|| {
            format!(
                "Node {index:?} not found in render pass input_nodes (compiler/runtime invariant violated)"
            )
        })?;
    inputs
        .get(slot)
        .copied()
        .ok_or_else(|| format!("inputs has no entry at slot {slot} for node {index:?}").into())
}

fn lookup_uniform_buffer<'a>(
    inputs: &[&'a VersionedRuntimeData],
    input_nodes: &[RuntimeNodeIndex],
    node_index: &RuntimeNodeIndex,
) -> Result<&'a wgpu::Buffer> {
    let entry = lookup_input(inputs, input_nodes, node_index)?;
    let RuntimeData::UniformBuffer(uniform_buffer_data) = &entry.data else {
        return Err(
            format!("Uniform buffer node {node_index:?} output is not a UniformBuffer").into(),
        );
    };
    Ok(&uniform_buffer_data.buffer)
}
