//! UBO and per-pass runtime-node construction for an ISF shader.

use super::DtnIsfRenderSizeExpression;
use super::compile::{
    CompiledPasses, NamedBuffer, PER_PASS_BIND_GROUP, SHARED_BIND_GROUP, SharedImageEntry,
    sampler_binding_name, size_field_name, texture_binding_name,
};
use super::parse as isf;
use crate::convert::convert_to_if_needed;
use crate::data_graph::*;
use crate::glsl::naga_module_to_wgsl;
use crate::gpu_helpers::{DtnConstantSampler, DtnInitialColorAttachment, NO_ANISOTROPY};
use crate::image::{flat_color_fallback, flat_color_image};
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::BindGroupLayouts;
use crate::shader_interface::{reflect_bind_group_layouts, reflect_ubo_layout};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use std::collections::HashMap;
use utils::OptionExt;
use utils::Result;
use values::prelude::*;

pub(super) const SHARED_UBO_NAME: &str = "_coollab_SharedUBO";

const TRANSPARENT: ColorValue = ColorValue::new(0., 0., 0., 0.);
/// Loud on purpose - it only ever shows when a TARGET is read out of order.
const MAGENTA: ColorValue = ColorValue::new(1., 0., 1., 1.);

/// A pass's raw `(WIDTH, HEIGHT)` expression pair - passes sharing one share a
/// render-size expression.
type RenderSizeKey = (Option<String>, Option<String>);
/// The deduplicated `DtnIsfRenderSizeExpression` producer per distinct size.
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

/// What the three graph-building steps of expanding one ISF share: the shader's
/// identity, its passes, the shared images every pass binds, and the graph they
/// all append to - plus the render-size expressions, which `new` dedupes once
/// and both later steps read. Cohesive rather than a bag of arguments: this is
/// the state of one expansion in flight. Deliberately not three `Dtn*` nodes -
/// see `157-Shared Compiler Helpers.md`.
pub(super) struct IsfExpansion<'a> {
    isf_name: &'a str,
    passes: &'a [isf::Pass],
    shared_image_entries: &'a [SharedImageEntry],
    render_size_expressions: RenderSizeExpressions,
    graph: &'a mut IrGraph,
}

impl<'a> IsfExpansion<'a> {
    pub(super) fn new(
        isf_name: &'a str,
        passes: &'a [isf::Pass],
        shared_image_entries: &'a [SharedImageEntry],
        value_input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
        graph: &'a mut IrGraph,
    ) -> Result<Self> {
        let render_size_expressions =
            create_render_size_expressions(isf_name, passes, value_input_producers, graph)?;
        Ok(Self {
            isf_name,
            passes,
            shared_image_entries,
            render_size_expressions,
            graph,
        })
    }
}

/// One `DtnIsfRenderSizeExpression` per distinct `(WIDTH, HEIGHT)` pair (passes
/// sharing a size share the node, so it's evaluated once per frame). Feeds each
/// pass's `render_size` pin and the shared UBO's size fields (named-buffer sizes
/// and output-pass RENDERSIZE fields). Pure graph construction - needs no shader.
/// See `100-Render Pass Output Size Pin.md`.
fn create_render_size_expressions(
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
        let render_size = {
            let mut render_size =
                DtnIsfRenderSizeExpression::new(pass.WIDTH.clone(), pass.HEIGHT.clone());
            render_size.label = Some(label);
            // The node declared one pin per `$name`; feed each from the INPUT of
            // that name, converting to the float the expression does maths on.
            let names: Vec<String> = render_size
                .input_pins()
                .iter()
                .map(|pin| pin.name().to_owned())
                .collect();
            for name in names {
                let producer = value_input_producers.get(&name).copied().with_context(|| format!("The WIDTH/HEIGHT expression of a pass references '${name}', but no INPUT with that name is declared - declare it in the INPUTS list"))?;
                let producer = convert_to_if_needed(graph, producer, DataType::Float)?;
                render_size.input_pin(&name)?.connect(producer)?;
            }
            graph.add_node(render_size)?
        };
        expressions.insert(key, render_size);
    }
    Ok(expressions)
}

impl IsfExpansion<'_> {
    pub(super) fn shared_ubo(
        &mut self,
        mut uniforms: UniformProducers,
        output_render_size_fields: &[(String, RenderSizeKey)],
        fragment_module: &naga::Module,
    ) -> Result<Option<OutputPin<DtyUniformBuffer>>> {
        // Size fields are declared `vec2` but produced as `ImageSize`; the explicit
        // `ImageSize -> Vec2` convert is inserted here (`convert_to_if_needed`).
        let isf_name = self.isf_name;
        for entry in self.shared_image_entries {
            let mut image_size = DtnImageSize::new(entry.producer);
            image_size.label = Some(format!("Size of '{}' ({isf_name})", entry.name));
            let producer = self.graph.add_node(image_size);
            uniforms.push((
                size_field_name(&entry.name),
                convert_to_if_needed(self.graph, producer, DataType::Vec2)?,
            ));
        }
        for pass in self.passes {
            let Some(target) = &pass.TARGET else { continue };
            let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
            uniforms.push((
                size_field_name(target),
                convert_to_if_needed(
                    self.graph,
                    self.render_size_expressions[&key],
                    DataType::Vec2,
                )?,
            ));
        }
        // Output (no-TARGET) passes render to the graph output at their own render
        // size; each distinct one contributes a RENDERSIZE field fed by that size.
        for (field, key) in output_render_size_fields {
            uniforms.push((
                field.clone(),
                convert_to_if_needed(
                    self.graph,
                    self.render_size_expressions[key],
                    DataType::Vec2,
                )?,
            ));
        }

        if uniforms.is_empty() {
            return Ok(None);
        }
        let layout = reflect_ubo_layout(fragment_module, SHARED_UBO_NAME)?;
        let mut ubo = DtnUniformBuffer::new(layout);
        ubo.label = Some(format!("Shared UBO ({isf_name})"));
        ubo.connect_uniforms(uniforms)?;
        Ok(Some(self.graph.add_node(ubo)))
    }

    pub(super) fn pass_nodes(
        self,
        compiled_passes: CompiledPasses,
        vertex_count: u32,
        named_buffers: &[NamedBuffer],
        shared_ubo: Option<OutputPin<DtyUniformBuffer>>,
    ) -> Result<OutputPin<DtyImage>> {
        let Self {
            isf_name,
            passes,
            shared_image_entries,
            render_size_expressions,
            graph,
        } = self;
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
                let mut read =
                    DtnFrameHistoryRead::new(history_id, flat_color_fallback(TRANSPARENT));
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
            // named buffers below vary. See the sampler TODO in
            // `ISF Extended.md` for exposing this per input.
            .map(|_| graph.add_node(isf_sampler(SamplerFilter::Linear)))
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
                graph.add_node(isf_sampler(filter))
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
        let shared_bind_group: Option<(u32, OutputPin<DtyBindGroup>)> = 'shared: {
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
        let vertex_end = graph.add_node(DtnConstant::new(IntValue(vertex_count.into())));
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
                        .with_internal_context(|| {
                            format!("no named buffer for the pass TARGET '{target}'")
                        })?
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
            let mut bind_groups: Vec<(u32, OutputPin<DtyBindGroup>)> = Vec::new();
            if let Some(shared) = shared_bind_group {
                bind_groups.push(shared);
            }
            if layouts.has_group(PER_PASS_BIND_GROUP) {
                let mut entries = Vec::new();
                for (buffer, sampler) in named_buffers.iter().zip(&named_buffer_samplers) {
                    let producer = match named_buffer_sources.get(&buffer.name) {
                        Some(node) => *node,
                        None => *magenta.get_or_insert_with(|| flat_color_image(graph, MAGENTA)),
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
                layouts.connect_to_render_pipeline(&mut pipeline);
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
                render_pass.set_vertex_end(vertex_end);
                render_pass.pipeline.connect(pipeline);
                // The render size is fed by the same `DtnIsfRenderSizeExpression` that feeds
                // this pass's RENDERSIZE shared-UBO field, so the expression is evaluated once.
                render_pass.render_size.connect(render_size_producer);
                render_pass.add_color_attachment("color", color_attachment);
                for (group_index, bind_group) in bind_groups {
                    render_pass.add_bind_group(group_index, bind_group);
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

        let output = output.context("ISF must have at least one pass")?;

        // An output pass with a custom WIDTH/HEIGHT renders at its own size; the runtime
        // fits the graph output to the requested render_size at the output boundary
        // (see `Runtime::render` and `81-Render Size at the Output Boundary.md`), so
        // no resize node is injected here.
        Ok(output)
    }
}

/// A sampler filtering both ways with `filter` and never reading the mip chain -
/// the reference ISF implementation has no mipmaps, so a shader's LOD bias is a
/// no-op there. See `132-Texture Sampling and VVISF Parity.md`.
fn isf_sampler(filter: SamplerFilter) -> DtnConstantSampler {
    DtnConstantSampler::new(
        filter,
        MipmapMode::Off,
        NO_ANISOTROPY,
        SamplerAddressModes::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_size_expression_needs_its_name_declared_as_an_input() {
        let pass = isf::Pass {
            TARGET: None,
            PERSISTENT: None,
            FLOAT: None,
            WIDTH: Some("$WIDTH * $undeclared".to_owned()),
            HEIGHT: None,
            DESCRIPTION: None,
        };
        let mut graph = IrGraph::new();
        assert!(
            create_render_size_expressions("test", &[pass], &HashMap::new(), &mut graph).is_err()
        );
    }
}
