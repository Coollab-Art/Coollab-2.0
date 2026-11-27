//! UBO and per-pass DataNode construction for an ISF shader.

use super::buffer_reads::textures_reached;
use super::compile::{
    NamedBuffer, PER_PASS_BIND_GROUP, PassTarget, SHARED_BIND_GROUP, SharedImageEntry,
    SharedImages, pass_target, sampler_binding_name, size_field_name, texture_binding_name,
};
use super::dtn_isf_render_size_expression::DtnIsfRenderSizeExpression;
use super::interface::image_accepts;
use super::parse as isf;
use super::pass_shaders::{CompiledPasses, VertexShaders};
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnConstantSampler, DtnInitialColorAttachment, NO_ANISOTROPY, TextureReads,
};
use compiler::image::flat_color_image;
use compiler::ir::*;
use compiler::pin::*;
use compiler::shader_interface::BindGroupLayouts;
use compiler::shader_interface::{reflect_bind_group_layouts, reflect_ubo_layout};
use compiler::{GlslUniformBlock, RoleProducers, connect_role_inputs, convert_implicitly};
use runtime::encoding_of_format;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use shader_utils::naga_module_to_wgsl;
use slots::prelude::*;
use slots::{Encoding, FloatWidth, InheritedRole, SimpleType};
use std::collections::{HashMap, HashSet};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

pub(super) const SHARED_UBO_NAME: &str = "_coollab_SharedUBO";

/// A pass's raw `(WIDTH, HEIGHT)` expression pair - passes sharing one share a
/// render-size expression.
pub(super) type RenderSizeKey = (Option<String>, Option<String>);
/// The deduplicated `DtnIsfRenderSizeExpression` producer per distinct size.
type RenderSizeExpressions = HashMap<RenderSizeKey, OutputPin<DtyImageSize>>;

pub(super) fn render_size_key(pass: &isf::Pass) -> RenderSizeKey {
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
    isf: &'a isf::ParsedIsf<'a>,
    passes: &'a [isf::Pass],
    shared_images: &'a SharedImages,
    render_size_expressions: RenderSizeExpressions,
    graph: &'a mut DataGraph,
}

impl<'a> IsfExpansion<'a> {
    pub(super) fn new(
        scene_name: &'a str,
        isf: &'a isf::ParsedIsf<'a>,
        passes: &'a [isf::Pass],
        shared_images: &'a SharedImages,
        input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
        render_size: OutputPin<DtyImageSize>,
        graph: &'a mut DataGraph,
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
            isf,
            passes,
            shared_images,
            render_size_expressions,
            graph,
        })
    }
}

/// One `DtnIsfRenderSizeExpression` per distinct `(WIDTH, HEIGHT)` pair (passes
/// sharing a size share the expression, so it's evaluated once per frame). Feeds each
/// pass's `render_size` pin and the shared UBO's size fields (named-buffer sizes
/// and output-pass RENDERSIZE fields). Pure graph construction - needs no shader.
/// `input_producers` feeds each ISF input, by name.
/// See `100-Render Pass Output Size Pin.md`.
fn create_render_size_expressions(
    scene_name: &str,
    passes: &[isf::Pass],
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    render_size: OutputPin<DtyImageSize>,
    graph: &mut DataGraph,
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
            // The expression declared one pin per `$name`; feed each from the INPUT of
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
                // A number, or a subtype of the number the expression does
                // maths on, which `insert_conversions` converts; a bool or
                // an enum is read as the number its uniform stores.
                let producer = if connects(&producer.data_type(), &DataType::NUMBER) {
                    Ok(producer)
                } else {
                    convert_implicitly(graph, producer, DataType::NUMBER)
                };
                producer
                    .and_then(|producer| expression.input_pin(&name)?.connect(producer))
                    .with_context(|| {
                        format!("a pass's WIDTH/HEIGHT reads '${name}', which is not a number")
                    })?;
            }
            graph.add_node(expression)
        };
        expressions.insert(key, size_expression);
    }
    Ok(expressions)
}

impl IsfExpansion<'_> {
    pub(super) fn add_shared_ubo(
        &mut self,
        mut uniforms: GlslUniformBlock,
        named_buffers: &[NamedBuffer],
        output_render_size_fields: &[(String, RenderSizeKey)],
        fragment_module: &naga::Module,
    ) -> Result<Option<OutputPin<DtyUniformBuffer>>> {
        // Size fields store a `vec2` but are fed an `ImageSize`, which the
        // compiler converts (`insert_conversions`).
        let scene_name = self.scene_name;
        for entry in &self.shared_images.entries {
            let mut image_size = DtnImageSize::new(entry.producer.clone());
            image_size.label = Some(format!("Size of '{}' ({scene_name})", entry.name));
            let producer = self.graph.add_node(image_size);
            uniforms.add_field(
                Encoding::Vector2(FloatWidth::F32),
                &size_field_name(&entry.name),
                producer,
                None,
            )?;
        }
        for buffer in named_buffers {
            uniforms.add_field(
                Encoding::Vector2(FloatWidth::F32),
                &size_field_name(&buffer.name),
                self.render_size_expressions[&buffer.size],
                None,
            )?;
        }
        // Each output (no-TARGET) pass reads the render size in its RENDERSIZE
        // field (`determine_passes`).
        for (field, key) in output_render_size_fields {
            uniforms.add_field(
                Encoding::Vector2(FloatWidth::F32),
                field,
                self.render_size_expressions[key],
                None,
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
    ) -> Result<(OutputPin<DtyColorImage>, Vec<Error>)> {
        let Self {
            scene_name,
            isf,
            passes,
            shared_images,
            render_size_expressions,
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
            add_shared_bindings(graph, &layouts, &shared_images.entries, shared_ubo)?;
        let mut buffers = NamedBufferReads::new(graph, named_buffers, &render_size_expressions)?;
        let mut warnings = Vec::new();

        // Bufferless fullscreen passes: every pass draws the same vertex count
        // (a triangle, or the custom-vertex quad), shared as one `DtnConstant`.
        let vertex_end = graph.add_node(DtnConstant::new(IntegerValue(vertex_count.into())));
        let vertex_shaders = add_vertex_shaders(graph, compiled_passes.vertex, passes.len())?;
        // Shared by every pass rendering in it.
        let mut joined_encoding = None;
        let mut output: Option<OutputPin<DtyColorImage>> = None;
        for (pass_index, ((pass, fragment_module), (vertex_shader, vertex_reads))) in passes
            .iter()
            .zip(compiled_passes.fragment)
            .zip(vertex_shaders)
            .enumerate()
        {
            let target = match &pass.TARGET {
                Some(target) => buffers.named(target)?.target,
                None => pass_target(isf, pass),
            };
            let target = match target {
                PassTarget::Format(format) => PassTargetPin::Format(format),
                PassTarget::JoinOfImageInputs => {
                    let joined = match joined_encoding {
                        Some(joined) => joined,
                        None => *joined_encoding
                            .insert(join_encodings(graph, &shared_images.image_inputs)?),
                    };
                    PassTargetPin::Encoding(joined)
                }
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
                // A named buffer holds what the passes render: `Color`s.
                bindings.extend(layouts.resolve_group_bindings(
                    PER_PASS_BIND_GROUP,
                    entries,
                    &TextureReads::All(image_accepts()),
                )?);
            }

            let pipeline = add_pipeline(
                graph,
                &label,
                target,
                vertex_shader,
                &fragment_module,
                &layouts,
            )?;
            let render_size = render_size_expressions[&render_size_key(pass)];
            let node = add_render_pass(
                graph,
                label,
                pipeline,
                target,
                render_size,
                vertex_end,
                bindings,
            )?;
            buffers.written(graph, passes, pass_index, node)?;
            output = Some(node);
        }

        let output = output.internal_context("an ISF always has at least one pass")?;

        // A no-TARGET pass renders at the render size (`determine_passes`); a
        // last pass into a named buffer keeps that buffer's size.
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

/// Group 0's bindings: its producers are all shared DataNodes (the single UBO +
/// input/imported/audio images), so they are resolved once and bound by every
/// pass.
fn add_shared_bindings(
    graph: &mut DataGraph,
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
    let mut reads = Vec::new();
    for entry in shared_image_entries {
        let sampler = *linear_sampler
            .get_or_insert_with(|| graph.add_node(isf_sampler(SamplerFilter::Linear)));
        entries.push((texture_binding_name(&entry.name), entry.producer.clone()));
        entries.push((sampler_binding_name(&entry.name), sampler.into_output_pin()));
        reads.push((texture_binding_name(&entry.name), entry.accepts.clone()));
    }
    layouts.resolve_group_bindings(SHARED_BIND_GROUP, entries, &TextureReads::ByName(reads))
}

/// What each named buffer reads as, as the passes are added in order.
struct NamedBufferReads<'b> {
    buffers: Vec<BufferRead<'b>>,
    /// By buffer name: the pass that last wrote it this frame, or, until one
    /// does, a persistent buffer's last frame. Pointing at the pass's DataNode is
    /// also what orders the passes (`31-Persistent Buffer Multipass Ordering.md`).
    sources: HashMap<String, OutputPin<DtyColorImage>>,
    /// By size, what a transient buffer no pass wrote yet this frame reads
    /// as, made on first need.
    unwritten: HashMap<RenderSizeKey, OutputPin<DtyColorImage>>,
}

/// One named buffer, as the passes read it.
struct BufferRead<'b> {
    buffer: &'b NamedBuffer,
    /// Shared by every pass.
    sampler: OutputPin<DtySampler>,
    size: OutputPin<DtyImageSize>,
}

impl<'b> NamedBufferReads<'b> {
    fn new(
        graph: &mut DataGraph,
        buffers: &'b [NamedBuffer],
        render_size_expressions: &RenderSizeExpressions,
    ) -> Result<Self> {
        let buffers: Vec<BufferRead<'b>> = buffers
            .iter()
            .map(|buffer| {
                // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
                // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
                // need linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
                let filter = if buffer.persistent_state.is_some() && !buffer.has_custom_size() {
                    SamplerFilter::Nearest
                } else {
                    SamplerFilter::Linear
                };
                BufferRead {
                    buffer,
                    sampler: graph.add_node(isf_sampler(filter)),
                    size: render_size_expressions[&buffer.size],
                }
            })
            .collect();
        // A persistent buffer reads last frame from its state, transparent on
        // the first frame - the expected ISF cleared-buffer start.
        let mut sources = HashMap::new();
        for read_buffer in &buffers {
            let Some(state) = &read_buffer.buffer.persistent_state else {
                continue;
            };
            let roles = RoleProducers::new().with(InheritedRole::render_size(), read_buffer.size);
            let mut read = DtnStateRead::new(state);
            read.steps_ago
                .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
            // Its seed fills the buffer's size.
            connect_role_inputs(&mut read, |role| roles.producer_of(role))?;
            sources.insert(read_buffer.buffer.name.clone(), graph.add_node(read));
        }
        Ok(Self {
            buffers,
            sources,
            unwritten: HashMap::new(),
        })
    }

    fn named(&self, name: &str) -> Result<&'b NamedBuffer> {
        self.buffers
            .iter()
            .map(|read| read.buffer)
            .find(|buffer| buffer.name == name)
            .with_internal_context(|| format!("no named buffer for the pass TARGET '{name}'"))
    }

    /// Group 1's entries for the pass `pass_index`, which reads the textures
    /// `reads`: a transient buffer it reads before any pass wrote it this
    /// frame reads transparent, and is warned about.
    fn binding_entries(
        &mut self,
        graph: &mut DataGraph,
        passes: &[isf::Pass],
        pass_index: usize,
        reads: &HashSet<String>,
        warnings: &mut Vec<Error>,
    ) -> Vec<(String, OutputPin<TypedAtConstruction>)> {
        let mut entries = Vec::new();
        for read in &self.buffers {
            let name = &read.buffer.name;
            let texture_name = texture_binding_name(name);
            let producer = match self.sources.get(name) {
                Some(source) => *source,
                None => {
                    if reads.contains(&texture_name) {
                        warnings.push(read_before_written(passes, pass_index, name));
                    }
                    *self
                        .unwritten
                        .entry(read.buffer.size.clone())
                        .or_insert_with(|| {
                            flat_color_image(graph, read.size, ColorValue::TRANSPARENT)
                        })
                }
            };
            entries.push((texture_name, producer.into_output_pin()));
            entries.push((sampler_binding_name(name), read.sampler.into_output_pin()));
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
        graph: &mut DataGraph,
        passes: &[isf::Pass],
        pass_index: usize,
        node: OutputPin<DtyColorImage>,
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

/// Each pass's vertex `DtnShaderModule`, with the textures it reads: one
/// every pass shares for the default vertex shader.
fn add_vertex_shaders(
    graph: &mut DataGraph,
    modules: VertexShaders<naga::Module>,
    pass_count: usize,
) -> Result<Vec<(OutputPin<DtyShader>, HashSet<String>)>> {
    let add = |graph: &mut DataGraph, module: &naga::Module| -> Result<_> {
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

/// What a pass renders into, once built: a `PassTarget` whose join is the
/// pin giving it.
#[derive(Clone, Copy)]
enum PassTargetPin {
    Format(wgpu::TextureFormat),
    /// The encoding the pin gives at runtime.
    Encoding(OutputPin<DtyImageEncoding>),
}

impl PassTargetPin {
    /// Adds the colour target rendering into it to `pipeline`.
    fn add_color_target_to(self, pipeline: &mut DtnRenderPipeline) {
        match self {
            PassTargetPin::Format(format) => pipeline.add_color_target(format),
            PassTargetPin::Encoding(encoding) => {
                pipeline.add_color_target_from_pin(encoding, None);
            }
        }
    }

    /// The attachment a pass renders into it through, its size and clear
    /// colour unplugged.
    fn initial_color_attachment(self) -> Result<DtnInitialColorAttachment> {
        match self {
            PassTargetPin::Format(format) => {
                DtnInitialColorAttachment::new(encoding_of_format(format)?)
            }
            PassTargetPin::Encoding(encoding) => {
                DtnInitialColorAttachment::encoded_from_pin(SimpleType::COLOR_IMAGE, encoding)
            }
        }
    }
}

/// The join of the encodings of `images`, the ISF's image inputs.
fn join_encodings(
    graph: &mut DataGraph,
    images: &[OutputPin<TypedAtConstruction>],
) -> Result<OutputPin<DtyImageEncoding>> {
    let mut join = DtnJoinImageEncodings::new();
    for image in images {
        join.add_image(image.clone())?;
    }
    Ok(graph.add_node(join))
}

fn add_pipeline(
    graph: &mut DataGraph,
    label: &str,
    target: PassTargetPin,
    vertex_shader: OutputPin<DtyShader>,
    fragment_module: &naga::Module,
    layouts: &BindGroupLayouts,
) -> Result<OutputPin<DtyRenderPipeline>> {
    // TODO(ISF) avoid the WGSL roundtrip once our naga fork matches wgpu's naga
    // version: hand the runtime the GLSL, for its `create_shader_module` to lower
    // and check, which keeps a source wgpu can show in errors and graphics debuggers
    // (a `ShaderSource::Naga` module has none).
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        naga_module_to_wgsl(fragment_module)?,
        ShaderStage::Fragment,
    ));
    let mut pipeline = DtnRenderPipeline::new();
    pipeline.label = Some(format!("{label} pipeline"));
    target.add_color_target_to(&mut pipeline);
    pipeline.vertex_shader.connect(vertex_shader);
    pipeline.fragment_shader.connect(fragment_shader);
    layouts.connect_to_render_pipeline(&mut pipeline);
    Ok(graph.add_node(pipeline))
}

/// The pass's sole output (one color attachment, no depth).
fn add_render_pass(
    graph: &mut DataGraph,
    label: String,
    pipeline: OutputPin<DtyRenderPipeline>,
    target: PassTargetPin,
    render_size: OutputPin<DtyImageSize>,
    vertex_end: OutputPin<DtyInteger>,
    bindings: Vec<BindingSlot>,
) -> Result<OutputPin<DtyColorImage>> {
    let color_attachment = {
        let mut color_attachment = target.initial_color_attachment()?;
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(color_attachment)
    };
    let mut render_pass = DtnRenderPass::new();
    render_pass.label = Some(label);
    render_pass.set_vertex_end(vertex_end);
    render_pass.pipeline.connect(pipeline);
    // An ISF renders `Color`, past 1 in a float pass.
    render_pass.add_color_attachment("color", color_attachment, SimpleType::COLOR_IMAGE);
    render_pass.add_bindings(bindings)?;
    graph
        .add_node(render_pass)
        .output_pin_named("color")?
        .try_typed::<DtyColorImage>()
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
        let mut graph = DataGraph::new();
        let render_size = graph.render_size();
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
