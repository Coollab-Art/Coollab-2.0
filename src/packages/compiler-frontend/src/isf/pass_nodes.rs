//! UBO and per-pass runtime-node construction for an ISF shader.

use super::compile::{
    CompiledPasses, NamedBuffer, PER_PASS_BIND_GROUP, SHARED_BIND_GROUP, SharedImageEntry,
    sampler_binding_name, size_field_name, texture_binding_name,
};
use super::parse as isf;
use crate::DtnInitialColorAttachment;
use crate::bind_group_layouts::BindGroupLayouts;
use crate::glsl::{naga_module_to_wgsl, reflect_bind_group_layouts, reflect_ubo_layout};
use crate::uniforms::{UniformProducers, connect_uniforms, producer_for_field};
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use std::collections::HashMap;
use utils::Result;
use values::prelude::*;

pub(super) const SHARED_UBO_NAME: &str = "_coollab_SharedUBO";

/// A pass's raw `(WIDTH, HEIGHT)` expression pair - passes sharing one share a
/// render-size expression.
type RenderSizeKey = (Option<String>, Option<String>);
/// The deduplicated `DtnRenderSizeExpression` producer per distinct size.
type RenderSizeExpressions = HashMap<RenderSizeKey, OutputPin<DtyImageSize>>;

/// The per-pass RENDERSIZE-to-shared-UBO-field mapping, derivable from `passes`
/// alone (which pass renders to what is a compile-time-fixed fact). See
/// `113-RENDERSIZE via Shared UBO and Per-Pass Define.md`.
pub(super) struct RenderSizeFields {
    /// Indexed by pass: the shared-UBO field each pass's `RENDERSIZE` maps to. A
    /// pass with `TARGET = t` reuses `t`'s existing `{t}CoollabSize` field; an
    /// output (no-`TARGET`) pass gets a dedicated output-size field.
    pub per_pass_field: Vec<String>,
    /// The distinct new fields to declare and feed for output (no-`TARGET`)
    /// passes, deduplicated by render size. Each carries the `RenderSizeKey` that
    /// feeds its value.
    pub output_fields: Vec<(String, RenderSizeKey)>,
}

/// Output passes sharing a render size share one output-size field (deduped by
/// `(WIDTH, HEIGHT)`); target passes reuse their target's existing size field.
pub(super) fn compute_render_size_fields(passes: &[isf::Pass]) -> RenderSizeFields {
    let mut per_pass_field = Vec::with_capacity(passes.len());
    let mut output_fields: Vec<(String, RenderSizeKey)> = Vec::new();
    for pass in passes {
        match &pass.TARGET {
            Some(target) => per_pass_field.push(size_field_name(target)),
            None => {
                let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
                let field = match output_fields.iter().find(|(_, existing)| *existing == key) {
                    Some((field, _)) => field.clone(),
                    None => {
                        let field = format!("_coollab_OutputRenderSize{}", output_fields.len());
                        output_fields.push((field.clone(), key));
                        field
                    }
                };
                per_pass_field.push(field);
            }
        }
    }
    RenderSizeFields {
        per_pass_field,
        output_fields,
    }
}

/// One `DtnRenderSizeExpression` per distinct `(WIDTH, HEIGHT)` pair (passes
/// sharing a size share the node, so it's evaluated once per frame). Feeds each
/// pass's `render_size` pin and the shared UBO's size fields (named-buffer sizes
/// and output-pass RENDERSIZE fields). Pure graph construction - needs no shader.
/// See `100-Render Pass Output Size Pin.md`.
pub(super) fn create_render_size_expressions(
    isf_name: &str,
    passes: &[isf::Pass],
    value_input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    graph: &mut IrGraph,
) -> Result<RenderSizeExpressions> {
    let mut expressions = RenderSizeExpressions::new();
    for pass in passes {
        let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        if expressions.contains_key(&key) {
            continue;
        }
        let label = match (&pass.WIDTH, &pass.HEIGHT) {
            (Some(w), Some(h)) => format!("RENDERSIZE ({w}, {h}) ({isf_name})"),
            _ => format!("RENDERSIZE ({isf_name})"),
        };
        let render_size_expr = build_render_size(pass, value_input_producers, graph)?;
        let producer = graph.add_node(DtnRenderSizeExpression {
            label: Some(label),
            render_size: render_size_expr,
        });
        expressions.insert(key, producer);
    }
    Ok(expressions)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_shared_ubo_node(
    isf_name: &str,
    mut uniforms: UniformProducers,
    shared_image_entries: &[SharedImageEntry],
    passes: &[isf::Pass],
    output_render_size_fields: &[(String, RenderSizeKey)],
    render_size_expressions: &RenderSizeExpressions,
    fragment_module: &naga::Module,
    graph: &mut IrGraph,
) -> Result<Option<OutputPin<DtyUniformBuffer>>> {
    // Size fields are declared `vec2` but produced as `ImageSize`; the explicit
    // `ImageSize -> Vec2` convert is inserted here (`producer_for_field`).
    for entry in shared_image_entries {
        let mut image_size = DtnImageSize::new(entry.producer);
        image_size.label = Some(format!("Size of '{}' ({isf_name})", entry.name));
        let producer = graph.add_node(image_size);
        uniforms.push((
            size_field_name(&entry.name),
            producer_for_field(graph, producer, "vec2")?,
        ));
    }
    for pass in passes {
        let Some(target) = &pass.TARGET else { continue };
        let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        uniforms.push((
            size_field_name(target),
            producer_for_field(graph, render_size_expressions[&key], "vec2")?,
        ));
    }
    // Output (no-TARGET) passes render to the graph output at their own render
    // size; each distinct one contributes a RENDERSIZE field fed by that size.
    for (field, key) in output_render_size_fields {
        uniforms.push((
            field.clone(),
            producer_for_field(graph, render_size_expressions[key], "vec2")?,
        ));
    }

    if uniforms.is_empty() {
        return Ok(None);
    }
    let layout = reflect_ubo_layout(fragment_module, SHARED_UBO_NAME)?;
    let mut ubo = DtnUniformBuffer::new(layout);
    ubo.label = Some(format!("Shared UBO ({isf_name})"));
    connect_uniforms(&mut ubo, uniforms)?;
    Ok(Some(graph.add_node(ubo)))
}

/// Builds the IR render-size expression, wiring an `DtnRenderSize` source into
/// the render-size pin (when `$WIDTH`/`$HEIGHT` or a `None` dimension needs it)
/// and the referenced value input's boundary-port producer into one pin per `$name`.
fn build_render_size(
    pass: &isf::Pass,
    value_input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    graph: &mut IrGraph,
) -> Result<IrRenderSize> {
    // None means "use render_size for that dimension" -> needs the render-size pin
    let mut depends_on_render_size = pass.WIDTH.is_none() || pass.HEIGHT.is_none();
    let mut named_inputs: Vec<InputPin<TypedAtConstruction>> = Vec::new();

    for expr in [&pass.WIDTH, &pass.HEIGHT].into_iter().flatten() {
        let (depends, names_in_expression) = extract_variables_used_in_expression(expr);
        if depends {
            depends_on_render_size = true;
        }
        for name_in_expression in names_in_expression {
            if named_inputs
                .iter()
                .any(|pin| pin.name == name_in_expression)
            {
                continue;
            }
            let producer = value_input_producers
                .get(&name_in_expression)
                .copied()
                .ok_or_else(|| {
                    format!(
                        "The WIDTH/HEIGHT expression of a pass references '${name_in_expression}', but no INPUT with that name is declared - declare it in the INPUTS list"
                    )
                })?;
            named_inputs.push(InputPin::new_connected(name_in_expression, producer));
        }
    }

    let render_size = depends_on_render_size.then(|| {
        let mut pin = InputPin::new("render_size");
        pin.connect(graph.add_node(DtnRenderSize));
        pin
    });

    Ok(IrRenderSize {
        width: pass.WIDTH.clone(),
        height: pass.HEIGHT.clone(),
        render_size,
        named_inputs,
    })
}

/// Returns `(depends_on_render_size, expression_names)`: `$WIDTH`/`$HEIGHT` set the
/// bool, every other `$NAME` goes into the list.
fn extract_variables_used_in_expression(expression: &str) -> (bool, Vec<String>) {
    let mut depends_on_render_size = false;
    let mut names_in_expression = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if !name.is_empty() {
                if name == "WIDTH" || name == "HEIGHT" {
                    depends_on_render_size = true;
                } else if !names_in_expression.contains(&name) {
                    names_in_expression.push(name);
                }
            }
        }
    }
    (depends_on_render_size, names_in_expression)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_pass_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    compiled_passes: CompiledPasses,
    vertex_count: u32,
    named_buffers: &[NamedBuffer],
    shared_image_entries: &[SharedImageEntry],
    shared_ubo: Option<OutputPin<DtyUniformBuffer>>,
    render_size_expressions: &RenderSizeExpressions,
    graph: &mut IrGraph,
) -> Result<OutputPin<DtyImage>> {
    // Seed the named-buffer read sources. A persistent buffer reads last frame
    // from its frame history (seeded here). A transient buffer is filled in as
    // its writing pass is built (below); until then it has no source.
    //
    // The two have different "not written yet" fallbacks, deliberately:
    //  - persistent, frame-0 warmup (ring miss) -> transparent, the expected ISF
    //    cleared-buffer start (an everyday correct state);
    //  - transient, read by a pass before the pass that writes it this frame ->
    //    magenta (below), a debug signal that a TARGET is read out of order.
    let mut named_buffer_sources: HashMap<String, OutputPin<DtyImage>> = HashMap::new();
    for buffer in named_buffers {
        if let Some(history_id) = buffer.persistent_history_id {
            let mut read = DtnFrameHistoryRead::new(history_id, transparent_fallback_graph()?);
            read.frames_ago
                .connect(graph.add_node(DtnConstant::new(IntValue(1))));
            let source = graph.add_node(read);
            named_buffer_sources.insert(buffer.name.clone(), source);
        }
    }
    // The magenta debug fallback for transient buffers read before being
    // written. Created lazily and reused (source nodes fold at codegen).
    let mut magenta: Option<OutputPin<DtyImage>> = None; // TODO remove

    // One sampler node per texture, shared by every pass's bind group.
    let shared_image_samplers: Vec<OutputPin<DtySampler>> = shared_image_entries
        .iter()
        // Every shared image (INPUT, IMPORTED, audio) samples linearly; only the
        // named buffers below vary. See the sampler TODO in `ISF Extended.md` for
        // exposing this per input.
        .map(|_| add_sampler(graph, SamplerFilter::Linear))
        .collect();
    let named_buffer_samplers: Vec<OutputPin<DtySampler>> = named_buffers
        .iter()
        .map(|buffer| {
            // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
            // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
            // need linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
            let filter = if buffer.persistent_history_id.is_some() && !buffer.has_custom_size {
                SamplerFilter::Nearest
            } else {
                SamplerFilter::Linear
            };
            add_sampler(graph, filter)
        })
        .collect();

    // The binding interface is pass-invariant (all passes compile from the same
    // source, only the PASSINDEX define varies), so reflect it once from pass 0.
    let reflected_layouts = reflect_bind_group_layouts(&[
        (
            &compiled_passes.vertex_modules[0],
            wgpu::ShaderStages::VERTEX,
        ),
        (
            &compiled_passes.fragment_modules[0],
            wgpu::ShaderStages::FRAGMENT,
        ),
    ])?;
    let mut layouts =
        BindGroupLayouts::add_to_graph(graph, reflected_layouts, &format!("'{isf_name}'"));

    // Group 0's producers are all shared nodes (the single UBO +
    // input/imported/audio images), so its bind group is built once and
    // connected to every pass's render pass.
    let shared_bind_group: Option<OutputPin<DtyBindGroup>> = 'shared: {
        if !layouts.has_group(SHARED_BIND_GROUP) {
            break 'shared None;
        }
        let mut entries = Vec::new();
        if let Some(shared_ubo) = shared_ubo {
            entries.push((SHARED_UBO_NAME.to_owned(), shared_ubo.into_output_pin()));
        }
        for (entry, sampler) in shared_image_entries.iter().zip(&shared_image_samplers) {
            entries.push((
                texture_binding_name(&entry.name),
                entry.producer.into_output_pin(),
            ));
            entries.push((sampler_binding_name(&entry.name), sampler.into_output_pin()));
        }
        Some(layouts.build_bind_group(
            graph,
            SHARED_BIND_GROUP,
            Some(format!("'{isf_name}' shared bind group")),
            entries,
        )?)
    };

    let is_multi_pass = passes.len() > 1;
    // Bufferless fullscreen passes: every pass draws the same vertex count
    // (a triangle, or the custom-vertex quad), shared as one constant node.
    let vertex_end = graph.add_node(DtnConstant::new(UintValue(vertex_count)));
    let mut output: Option<OutputPin<DtyImage>> = None;
    for (pass_index, ((pass, fragment_module), vertex_module)) in passes
        .iter()
        .zip(compiled_passes.fragment_modules)
        .zip(compiled_passes.vertex_modules)
        .enumerate()
    {
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        let render_size_producer = render_size_expressions[&render_size_key];

        let output_format = match &pass.TARGET {
            Some(target) => {
                named_buffers
                    .iter()
                    .find(|b| b.name == *target)
                    .expect("Named buffer not found")
                    .format
            }
            None => super::compile::pass_output_format(pass),
        };

        // Create the shader node
        let label = if is_multi_pass {
            let target_suffix = pass
                .TARGET
                .as_ref()
                .map(|t| format!(" ({t})"))
                .unwrap_or_default();
            format!("'{isf_name}' Pass {pass_index}{target_suffix}")
        } else {
            format!("'{isf_name}'")
        };

        // Group 0 is the shared bind group; group 1 (named-buffer textures) is
        // per-pass, because a buffer's producer depends on which passes ran
        // before this one (`named_buffer_sources` is updated as passes are built).
        let mut bind_groups: Vec<OutputPin<DtyBindGroup>> = Vec::new();
        if let Some(shared) = shared_bind_group {
            bind_groups.push(shared);
        }
        if layouts.has_group(PER_PASS_BIND_GROUP) {
            let mut entries = Vec::new();
            for (buffer, sampler) in named_buffers.iter().zip(&named_buffer_samplers) {
                let producer = match named_buffer_sources.get(&buffer.name) {
                    Some(node) => *node,
                    None => *magenta.get_or_insert_with(|| {
                        let color =
                            graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.)));
                        let mut flat_color = DtnFlatColorImage::new();
                        flat_color.color.connect(color);
                        flat_color.size.connect(graph.add_node(DtnRenderSize));
                        graph.add_node(flat_color)
                    }),
                };
                entries.push((
                    texture_binding_name(&buffer.name),
                    producer.into_output_pin(),
                ));
                entries.push((
                    sampler_binding_name(&buffer.name),
                    sampler.into_output_pin(),
                ));
            }
            bind_groups.push(layouts.build_bind_group(
                graph,
                PER_PASS_BIND_GROUP,
                Some(format!("{label} bind group")),
                entries,
            )?);
        }

        // TODO(ISF) switch the shader code from WGSL to ShaderSource::Naga (or keep
        // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
        // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
        let vertex_shader = graph.add_node(DtnShaderModule::wgsl(
            naga_module_to_wgsl(&vertex_module)?,
            ShaderStage::Vertex,
        ));
        let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
            naga_module_to_wgsl(&fragment_module)?,
            ShaderStage::Fragment,
        ));
        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.label = Some(format!("{label} pipeline"));
            pipeline.color_targets = vec![output_format.into()];
            pipeline.vertex_shader.connect(vertex_shader);
            pipeline.fragment_shader.connect(fragment_shader);
            layouts.connect_to_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let color_attachment = {
            let mut color_attachment = DtnInitialColorAttachment::new(output_format);
            color_attachment.size.connect(render_size_producer);
            color_attachment
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 0.0))));
            graph.add_node(color_attachment)?
        };

        // The pass's sole output (one color attachment, no depth).
        let node = {
            let mut render_pass = DtnRenderPass::new();
            render_pass.label = Some(label);
            render_pass.vertex_end.connect(vertex_end);
            render_pass.pipeline.connect(pipeline);
            // The render size is fed by the same `DtnRenderSizeExpression` that feeds
            // this pass's RENDERSIZE shared-UBO field, so the expression is evaluated once.
            render_pass.render_size.connect(render_size_producer);
            render_pass.add_color_attachment("color", color_attachment);
            for bind_group in bind_groups {
                render_pass.add_bind_group(bind_group);
            }
            graph
                .add_node(render_pass)
                .output_pin_named("color")?
                .try_typed::<DtyImage>()?
        };

        // A persistent buffer captures this pass's output into its frame history,
        // read back as last frame next frame.
        if let Some(history_id) = pass.TARGET.as_ref().and_then(|target| {
            named_buffers
                .iter()
                .find(|b| b.name == *target)
                .and_then(|b| b.persistent_history_id)
        }) {
            // ISF feedback is ping-pong: the buffer only ever reads 1 frame ago.
            let mut write = DtnFrameHistoryWrite::new(history_id, 1);
            write.image.connect(node);
            graph.add_node(write);
        }

        // Update named buffer sources for subsequent passes.
        // Both persistent and transient buffers point at this pass node here to
        // create a dependency edge ensuring correct execution order.
        // See `31-Persistent Buffer Multipass Ordering.md`
        if let Some(target) = &pass.TARGET {
            named_buffer_sources.insert(target.clone(), node);
        }

        output = Some(node);
    }
    layouts.verify_all_bind_groups_created()?;

    let output = output.ok_or("ISF must have at least one pass")?;

    // An output pass with a custom WIDTH/HEIGHT renders at its own size; the runtime
    // fits the graph output to the requested render_size at the output boundary
    // (see `Runtime::render` and `81-Render Size at the Output Boundary.md`), so
    // no resize node is injected here.
    Ok(output)
}

/// A sampler filtering both ways with `filter` and never reading the mip chain -
/// the reference ISF implementation has no mipmaps, so a shader's LOD bias is a
/// no-op there. See `132-Texture Sampling and VVISF Parity.md`.
fn add_sampler(graph: &mut IrGraph, filter: SamplerFilter) -> OutputPin<DtySampler> {
    let mut sampler = DtnSampler::new();
    let filter = graph.add_node(DtnConstant::new(filter));
    sampler.magnification.connect(filter);
    sampler.minification.connect(filter);
    sampler
        .mipmap_mode
        .connect(graph.add_node(DtnConstant::new(MipmapMode::Off)));
    graph.add_node(sampler)
}

/// A fully transparent image: what a persistent buffer reads before it has ever
/// been written. Its own compilation unit (no parameters, one Image out).
/// A fully transparent image: what a persistent buffer reads before it has ever
/// been written. Its own compilation unit (no parameters, one Image out).
fn transparent_fallback_graph() -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let color = graph
        .add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.)))
        .output_pin()?;
    let size = graph.add_node(DtnRenderSize).output_pin()?;
    let flat_color = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.color.connect(color)?;
        flat_color.size.connect(size)?;
        graph.add_node(flat_color).output_pin()?
    };
    graph.set_output(flat_color);
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_render_size_variables_picks_up_width_height() {
        let (depends, vars) = extract_variables_used_in_expression("$WIDTH/2");
        assert!(depends);
        assert!(vars.is_empty());
    }

    #[test]
    fn extract_render_size_variables_picks_up_named_vars() {
        let (depends, vars) = extract_variables_used_in_expression("$scale * 2");
        assert!(!depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_dedupes_repeats() {
        let (_, vars) = extract_variables_used_in_expression("$scale * $scale + $offset");
        assert_eq!(vars, vec!["scale", "offset"]);
    }

    #[test]
    fn extract_render_size_variables_mixed() {
        let (depends, vars) = extract_variables_used_in_expression("floor($WIDTH/$scale)");
        assert!(depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_no_dollars() {
        let (depends, vars) = extract_variables_used_in_expression("floor(1.0 + 2.0)");
        assert!(!depends);
        assert!(vars.is_empty());
    }

    #[test]
    fn build_render_size_errors_on_undeclared_name() {
        let pass = isf::Pass {
            TARGET: None,
            PERSISTENT: None,
            FLOAT: None,
            WIDTH: Some("$WIDTH * $undeclared".to_owned()),
            HEIGHT: None,
            DESCRIPTION: None,
        };
        let mut graph = IrGraph::new();
        assert!(build_render_size(&pass, &HashMap::new(), &mut graph).is_err());
    }
}
