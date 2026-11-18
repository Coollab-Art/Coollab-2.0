//! UBO and per-pass runtime-node construction for an ISF shader.

use super::buffer_reads::textures_reached;
use super::compile::{
    NamedBuffer, PER_PASS_BIND_GROUP, SHARED_BIND_GROUP, SharedImageEntry, pass_output_format,
    sampler_binding_name, size_field_name, texture_binding_name,
};
use super::dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
use super::parse as isf;
use super::pass_shaders::{CompiledPasses, VertexShaders};
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnConstantSampler, DtnInitialColorAttachment, NO_ANISOTROPY};
use compiler::image::flat_color_image;
use compiler::ir::*;
use compiler::pin::*;
use compiler::shader_interface::BindGroupLayouts;
use compiler::shader_interface::{reflect_bind_group_layouts, reflect_ubo_layout};
use compiler::{GlslUniformBlock, RoleProducers, connect_role_inputs, convert_to_if_needed};
use glsl_utils::naga_module_to_wgsl;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use slots::prelude::*;
use slots::{Encoding, FloatWidth, InheritedRole};
use std::collections::{HashMap, HashSet};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

pub(super) const SHARED_UBO_NAME: &str = "_coollab_SharedUBO";

/// A pass's raw `(WIDTH, HEIGHT)` expression pair - passes sharing one share a
/// render-size expression.
type RenderSizeKey = (Option<String>, Option<String>);
/// The deduplicated `DtnIsfRenderSizeExpression` producer per distinct size.
type RenderSizeExpressions = HashMap<RenderSizeKey, OutputPin<DtyImageSize>>;

fn render_size_key(pass: &isf::Pass) -> RenderSizeKey {
    (pass.WIDTH.clone(), pass.HEIGHT.clone())
}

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
                let key = render_size_key(pass);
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

/// The state of one ISF's expansion in flight, which its graph-building steps
/// share. Deliberately not `Dtn*` nodes - see `157-Shared Compiler Helpers.md`.
pub(super) struct IsfExpansion<'a> {
    scene_name: &'a str,
    passes: &'a [isf::Pass],
    shared_image_entries: &'a [SharedImageEntry],
    render_size_expressions: RenderSizeExpressions,
    /// The scene's render size, its caller's.
    render_size: OutputPin<DtyImageSize>,
    graph: &'a mut IrGraph,
}

impl<'a> IsfExpansion<'a> {
    pub(super) fn new(
        scene_name: &'a str,
        passes: &'a [isf::Pass],
        shared_image_entries: &'a [SharedImageEntry],
        input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
        render_size: OutputPin<DtyImageSize>,
        graph: &'a mut IrGraph,
    ) -> Result<Self> {
        let render_size_expressions = create_render_size_expressions(
            scene_name,
            passes,
            input_producers,
            render_size,
            graph,
        )?;
        Ok(Self {
            scene_name,
            passes,
            shared_image_entries,
            render_size_expressions,
            render_size,
            graph,
        })
    }
}

/// One `DtnIsfRenderSizeExpression` per distinct `(WIDTH, HEIGHT)` pair (passes
/// sharing a size share the node, so it's evaluated once per frame). Feeds each
/// pass's `render_size` pin and the shared UBO's size fields (named-buffer sizes
/// and output-pass RENDERSIZE fields). Pure graph construction - needs no shader.
/// `input_producers` feeds each ISF input, by name.
/// See `100-Render Pass Output Size Pin.md`.
fn create_render_size_expressions(
    scene_name: &str,
    passes: &[isf::Pass],
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    render_size: OutputPin<DtyImageSize>,
    graph: &mut IrGraph,
) -> Result<RenderSizeExpressions> {
    let mut expressions = RenderSizeExpressions::new();
    for pass in passes {
        let key = render_size_key(pass);
        if expressions.contains_key(&key) {
            continue;
        }
        let label = match (&pass.WIDTH, &pass.HEIGHT) {
            (Some(width), Some(height)) => format!("RENDERSIZE ({width}, {height}) ({scene_name})"),
            _ => format!("RENDERSIZE ({scene_name})"),
        };
        let size_expression = {
            let mut expression =
                DtnIsfRenderSizeExpression::new(pass.WIDTH.as_deref(), pass.HEIGHT.as_deref());
            expression.label = Some(label);
            expression.render_size.connect(render_size);
            // The node declared one pin per `$name`; feed each from the INPUT of
            // that name, converting to the float the expression does maths on.
            let names: Vec<String> = expression.named_inputs().map(str::to_owned).collect();
            for name in names {
                let producer = input_producers
                    .get(&name)
                    .cloned()
                    .with_context(|| {
                        format!("a pass's WIDTH/HEIGHT reads '${name}', which no INPUT declares")
                    })
                    .fix("declare it in INPUTS")?;
                let producer = convert_to_if_needed(graph, producer, DataType::NUMBER)
                    .with_context(|| {
                        format!("a pass's WIDTH/HEIGHT reads '${name}', which is not a number")
                    })?;
                expression.input_pin(&name)?.connect(producer)?;
            }
            graph.add_node(expression)?
        };
        expressions.insert(key, size_expression);
    }
    Ok(expressions)
}

impl IsfExpansion<'_> {
    pub(super) fn add_shared_ubo(
        &mut self,
        mut uniforms: GlslUniformBlock,
        output_render_size_fields: &[(String, RenderSizeKey)],
        fragment_module: &naga::Module,
    ) -> Result<Option<OutputPin<DtyUniformBuffer>>> {
        // Size fields are declared `vec2` but produced as `ImageSize`: `add_field`
        // inserts the explicit `ImageSize -> Vec2` convert.
        let scene_name = self.scene_name;
        for entry in self.shared_image_entries {
            let mut image_size = DtnImageSize::new(entry.producer);
            image_size.label = Some(format!("Size of '{}' ({scene_name})", entry.name));
            let producer = self.graph.add_node(image_size);
            uniforms.add_field(
                self.graph,
                Encoding::Vector2(FloatWidth::F32),
                &size_field_name(&entry.name),
                producer,
            )?;
        }
        // A TARGET several passes render into gets one field, sized as the last
        // of them renders it: what its persistent state keeps.
        let mut sized_targets = HashSet::new();
        for pass in self.passes.iter().rev() {
            let Some(target) = &pass.TARGET else { continue };
            if !sized_targets.insert(target) {
                continue;
            }
            uniforms.add_field(
                self.graph,
                Encoding::Vector2(FloatWidth::F32),
                &size_field_name(target),
                self.render_size_expressions[&render_size_key(pass)],
            )?;
        }
        // Output (no-TARGET) passes render to the graph output at their own render
        // size; each distinct one contributes a RENDERSIZE field fed by that size.
        for (field, key) in output_render_size_fields {
            uniforms.add_field(
                self.graph,
                Encoding::Vector2(FloatWidth::F32),
                field,
                self.render_size_expressions[key],
            )?;
        }

        if uniforms.fields.is_empty() {
            return Ok(None);
        }
        let mut layout = reflect_ubo_layout(fragment_module, SHARED_UBO_NAME)?;
        let uniforms = uniforms.into_producers_declared_in(&mut layout)?;
        let mut ubo = DtnUniformBuffer::new(layout);
        ubo.label = Some(format!("Shared UBO ({scene_name})"));
        ubo.connect_uniforms(uniforms)?;
        Ok(Some(self.graph.add_node(ubo)))
    }

    /// The image of the last pass, and a warning for each pass reading a
    /// buffer no pass wrote yet this frame.
    pub(super) fn add_pass_nodes(
        self,
        compiled_passes: CompiledPasses,
        vertex_count: u32,
        named_buffers: &[NamedBuffer],
        shared_ubo: Option<OutputPin<DtyUniformBuffer>>,
    ) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
        let Self {
            scene_name,
            passes,
            shared_image_entries,
            render_size_expressions,
            render_size,
            graph,
        } = self;

        // The binding interface is pass-invariant (all passes compile from the same
        // source, only the PASSINDEX define varies), so reflect it once from pass 0.
        let first_vertex_module = match &compiled_passes.vertex {
            VertexShaders::Shared(module) => &**module,
            VertexShaders::PerPass(modules) => &modules[0],
        };
        let reflected_layouts = reflect_bind_group_layouts(&[
            (first_vertex_module, wgpu::ShaderStages::VERTEX),
            (&compiled_passes.fragment[0], wgpu::ShaderStages::FRAGMENT),
        ])?;
        let layouts =
            BindGroupLayouts::add_to_graph(graph, reflected_layouts, &format!("'{scene_name}'"));
        let shared_bindings =
            add_shared_bindings(graph, &layouts, shared_image_entries, shared_ubo)?;
        let buffer_sizes = named_buffers
            .iter()
            .map(|buffer| buffer_size(passes, &render_size_expressions, render_size, &buffer.name))
            .collect();
        let mut buffers = NamedBufferReads::new(graph, named_buffers, buffer_sizes)?;
        let mut warnings = Vec::new();

        // Bufferless fullscreen passes: every pass draws the same vertex count
        // (a triangle, or the custom-vertex quad), shared as one constant node.
        let vertex_end = graph.add_node(DtnConstant::new(IntegerValue(vertex_count.into())));
        let vertex_shaders = add_vertex_shaders(graph, compiled_passes.vertex, passes.len())?;
        let mut output: Option<OutputPin<DtyImage>> = None;
        for (pass_index, ((pass, fragment_module), (vertex_shader, vertex_reads))) in passes
            .iter()
            .zip(compiled_passes.fragment)
            .zip(vertex_shaders)
            .enumerate()
        {
            let output_format = match &pass.TARGET {
                Some(target) => buffers.named(target)?.format,
                None => pass_output_format(pass),
            };
            let label = pass_label(scene_name, passes, pass_index);

            // Group 0 is shared; group 1 (named-buffer textures) is per-pass,
            // because a buffer's producer depends on which passes ran before
            // this one.
            let mut bindings = shared_bindings.clone();
            if layouts.has_group(PER_PASS_BIND_GROUP) {
                let mut reads = textures_reached(&fragment_module);
                reads.extend(vertex_reads);
                let entries =
                    buffers.binding_entries(graph, passes, pass_index, &reads, &mut warnings);
                bindings.extend(layouts.resolve_group_bindings(PER_PASS_BIND_GROUP, entries)?);
            }

            let pipeline = add_pipeline(
                graph,
                &label,
                output_format,
                vertex_shader,
                &fragment_module,
                &layouts,
            )?;
            let render_size = render_size_expressions[&render_size_key(pass)];
            let node = add_render_pass(
                graph,
                label,
                pipeline,
                output_format,
                render_size,
                vertex_end,
                bindings,
            )?;
            buffers.written(graph, passes, pass_index, node)?;
            output = Some(node);
        }

        let output = output.internal_context("an ISF always has at least one pass")?;

        // The output pass renders at the render size: WIDTH/HEIGHT size only
        // a named buffer (`determine_passes`).
        Ok((output, warnings))
    }
}

fn pass_label(scene_name: &str, passes: &[isf::Pass], pass_index: usize) -> String {
    if passes.len() == 1 {
        return format!("'{scene_name}'");
    }
    let target_suffix = passes
        .get(pass_index)
        .and_then(|pass| pass.TARGET.as_ref())
        .map(|target| format!(" ({target})"))
        .unwrap_or_default();
    format!("'{scene_name}' Pass {pass_index}{target_suffix}")
}

/// Group 0's bindings: its producers are all shared nodes (the single UBO +
/// input/imported/audio images), so they are resolved once and bound by every
/// pass.
fn add_shared_bindings(
    graph: &mut IrGraph,
    layouts: &BindGroupLayouts,
    shared_image_entries: &[SharedImageEntry],
    shared_ubo: Option<OutputPin<DtyUniformBuffer>>,
) -> Result<Vec<BindingSlot>> {
    if !layouts.has_group(SHARED_BIND_GROUP) {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    if let Some(shared_ubo) = shared_ubo {
        entries.push((SHARED_UBO_NAME.to_owned(), shared_ubo.into_output_pin()));
    }
    // Every shared image (INPUT, IMPORTED, audio) samples linearly, through one
    // sampler; only the named buffers vary. See the sampler TODO in
    // `ISF Extended.md` for exposing this per input.
    let mut linear_sampler = None;
    for entry in shared_image_entries {
        let sampler = *linear_sampler
            .get_or_insert_with(|| graph.add_node(isf_sampler(SamplerFilter::Linear)));
        entries.push((
            texture_binding_name(&entry.name),
            entry.producer.into_output_pin(),
        ));
        entries.push((sampler_binding_name(&entry.name), sampler.into_output_pin()));
    }
    layouts.resolve_group_bindings(SHARED_BIND_GROUP, entries)
}

/// What each named buffer reads as, as the passes are added in order.
struct NamedBufferReads<'b> {
    buffers: &'b [NamedBuffer],
    /// One per buffer, shared by every pass.
    samplers: Vec<OutputPin<DtySampler>>,
    /// By buffer name: the pass that last wrote it this frame, or, until one
    /// does, a persistent buffer's last frame. Pointing at the pass node is
    /// also what orders the passes (`31-Persistent Buffer Multipass Ordering.md`).
    sources: HashMap<String, OutputPin<DtyImage>>,
    /// By buffer, what a transient one no pass wrote yet this frame reads
    /// as, made on first need.
    unwritten: Vec<Option<OutputPin<DtyImage>>>,
    /// By buffer, its size: its own, or the render size.
    sizes: Vec<OutputPin<DtyImageSize>>,
}

impl<'b> NamedBufferReads<'b> {
    fn new(
        graph: &mut IrGraph,
        buffers: &'b [NamedBuffer],
        sizes: Vec<OutputPin<DtyImageSize>>,
    ) -> Result<Self> {
        let samplers = buffers
            .iter()
            .map(|buffer| {
                // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
                // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
                // need linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
                let filter = if buffer.persistent_state.is_some() && !buffer.has_custom_size {
                    SamplerFilter::Nearest
                } else {
                    SamplerFilter::Linear
                };
                graph.add_node(isf_sampler(filter))
            })
            .collect();
        // A persistent buffer reads last frame from its state, transparent on
        // the first frame - the expected ISF cleared-buffer start.
        let mut sources = HashMap::new();
        for (buffer, size) in buffers.iter().zip(&sizes) {
            let Some(state) = &buffer.persistent_state else {
                continue;
            };
            let roles = RoleProducers::new().with(InheritedRole::render_size(), *size);
            let mut read = DtnStateRead::new(state);
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
            // Its initial value fills the buffer's size.
            connect_role_inputs(&mut read, |role| roles.producer_of(role))?;
            sources.insert(buffer.name.clone(), graph.add_node(read));
        }
        Ok(Self {
            buffers,
            samplers,
            sources,
            unwritten: vec![None; buffers.len()],
            sizes,
        })
    }

    fn named(&self, name: &str) -> Result<&'b NamedBuffer> {
        self.buffers
            .iter()
            .find(|buffer| buffer.name == name)
            .with_internal_context(|| format!("no named buffer for the pass TARGET '{name}'"))
    }

    /// Group 1's entries for the pass `pass_index`, which reads the textures
    /// `reads`: a transient buffer it reads before any pass wrote it this
    /// frame reads transparent, and is warned about.
    fn binding_entries(
        &mut self,
        graph: &mut IrGraph,
        passes: &[isf::Pass],
        pass_index: usize,
        reads: &HashSet<String>,
        warnings: &mut Vec<Error>,
    ) -> Vec<(String, OutputPin<TypedAtConstruction>)> {
        let mut entries = Vec::new();
        for (index, (buffer, sampler)) in self.buffers.iter().zip(&self.samplers).enumerate() {
            let texture_name = texture_binding_name(&buffer.name);
            let producer = match self.sources.get(&buffer.name) {
                Some(source) => *source,
                None => {
                    if reads.contains(&texture_name) {
                        warnings.push(read_before_written(passes, pass_index, &buffer.name));
                    }
                    *self.unwritten[index].get_or_insert_with(|| {
                        flat_color_image(graph, self.sizes[index], ColorValue::TRANSPARENT)
                    })
                }
            };
            entries.push((texture_name, producer.into_output_pin()));
            entries.push((
                sampler_binding_name(&buffer.name),
                sampler.into_output_pin(),
            ));
        }
        entries
    }

    /// The pass `pass_index` rendered `node` into its TARGET, if it has one:
    /// what the later passes read of it, and, from the last pass rendering
    /// into a persistent buffer, its state for the next frame. An earlier
    /// pass into it only feeds the later ones this frame: a state has one
    /// writer.
    fn written(
        &mut self,
        graph: &mut IrGraph,
        passes: &[isf::Pass],
        pass_index: usize,
        node: OutputPin<DtyImage>,
    ) -> Result<()> {
        let Some(target) = passes.get(pass_index).and_then(|pass| pass.TARGET.as_ref()) else {
            return Ok(());
        };
        let is_last_into_its_target = passes
            .iter()
            .skip(pass_index + 1)
            .all(|later| later.TARGET.as_ref() != Some(target));
        if let Some(state) = &self.named(target)?.persistent_state
            && is_last_into_its_target
        {
            let mut write = DtnStateWrite::new(state);
            write.next.connect(node);
            graph.add_node(write);
        }
        self.sources.insert(target.clone(), node);
        Ok(())
    }
}

/// The size of the named buffer `name`: what the last pass rendering into it
/// says, as the UBO's size field reads it.
fn buffer_size(
    passes: &[isf::Pass],
    render_size_expressions: &RenderSizeExpressions,
    render_size: OutputPin<DtyImageSize>,
    name: &str,
) -> OutputPin<DtyImageSize> {
    passes
        .iter()
        .rev()
        .find(|pass| pass.TARGET.as_deref() == Some(name))
        .and_then(|pass| render_size_expressions.get(&render_size_key(pass)))
        .copied()
        .unwrap_or(render_size)
}

/// A pass reading `buffer`, which no pass wrote yet this frame, reads it
/// transparent: what it tells the user.
fn read_before_written(passes: &[isf::Pass], pass_index: usize, buffer: &str) -> Error {
    let writer = passes
        .iter()
        .position(|pass| pass.TARGET.as_deref() == Some(buffer));
    let headline = match writer {
        Some(writer) if writer != pass_index => format!(
            "pass {pass_index} reads the buffer '{buffer}' before pass {writer} writes it, so it reads transparent"
        ),
        _ => format!(
            "pass {pass_index} reads the buffer '{buffer}' before writing it, so it reads transparent"
        ),
    };
    user_error!("{headline}")
        .fix("make the buffer PERSISTENT to read its last frame, or reorder the PASSES")
}

/// Each pass's vertex shader node, with the textures it reads: one node
/// every pass shares for the default vertex shader.
fn add_vertex_shaders(
    graph: &mut IrGraph,
    modules: VertexShaders<naga::Module>,
    pass_count: usize,
) -> Result<Vec<(OutputPin<DtyShader>, HashSet<String>)>> {
    let add = |graph: &mut IrGraph, module: &naga::Module| -> Result<_> {
        let shader = graph.add_node(DtnShaderModule::wgsl(
            naga_module_to_wgsl(module)?,
            ShaderStage::Vertex,
        ));
        Ok((shader, textures_reached(module)))
    };
    match modules {
        VertexShaders::Shared(module) => Ok(vec![add(graph, &module)?; pass_count]),
        VertexShaders::PerPass(modules) => {
            modules.iter().map(|module| add(graph, module)).collect()
        }
    }
}

fn add_pipeline(
    graph: &mut IrGraph,
    label: &str,
    output_format: wgpu::TextureFormat,
    vertex_shader: OutputPin<DtyShader>,
    fragment_module: &naga::Module,
    layouts: &BindGroupLayouts,
) -> Result<OutputPin<DtyRenderPipeline>> {
    // TODO(ISF) switch the shader code from WGSL to ShaderSource::Naga (or keep
    // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
    // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        naga_module_to_wgsl(fragment_module)?,
        ShaderStage::Fragment,
    ));
    let mut pipeline = DtnRenderPipeline::new();
    pipeline.label = Some(format!("{label} pipeline"));
    pipeline.color_targets = vec![output_format.into()];
    pipeline.vertex_shader.connect(vertex_shader);
    pipeline.fragment_shader.connect(fragment_shader);
    layouts.connect_to_render_pipeline(&mut pipeline);
    Ok(graph.add_node(pipeline))
}

/// The pass's sole output (one color attachment, no depth).
fn add_render_pass(
    graph: &mut IrGraph,
    label: String,
    pipeline: OutputPin<DtyRenderPipeline>,
    output_format: wgpu::TextureFormat,
    render_size: OutputPin<DtyImageSize>,
    vertex_end: OutputPin<DtyInteger>,
    bindings: Vec<BindingSlot>,
) -> Result<OutputPin<DtyImage>> {
    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(output_format);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(color_attachment)?
    };
    let mut render_pass = DtnRenderPass::new();
    render_pass.label = Some(label);
    render_pass.set_vertex_end(vertex_end);
    render_pass.pipeline.connect(pipeline);
    render_pass.add_color_attachment("color", color_attachment);
    render_pass.add_bindings(bindings)?;
    graph
        .add_node(render_pass)
        .output_pin_named("color")?
        .try_typed::<DtyImage>()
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
        let render_size = graph.add_node(DtnParameterDyn::new(0, DataType::IMAGE_SIZE));
        let render_size = render_size.try_typed().unwrap();
        assert!(
            create_render_size_expressions(
                "test",
                &[pass],
                &HashMap::new(),
                render_size,
                &mut graph
            )
            .is_err()
        );
    }
}
