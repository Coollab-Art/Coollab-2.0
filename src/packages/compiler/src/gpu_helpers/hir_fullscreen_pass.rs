use super::{ColorTarget, UniformFields};
use crate::GlslUniformBlock;
use crate::hir_graph::{HirNode, *};
use crate::ir::*;
use crate::parse_wgsl::parse_wgsl_we_wrote;
use crate::pin::*;
use crate::shader_interface::{ShaderInterface, TextureReads, reflect_fragment_outputs};
use runtime::operations::prelude::{DataType, DtyColorAttachment, ShaderStage};
use runtime::operations::wgpu;
use slots::prelude::IntegerValue;
use slots::{LeafType, SlotType};
use std::sync::LazyLock;
use utils::{Error, Result, internal_error};

/// The vertex stage every `HirFullscreenPass` pairs its fragment with. Draws one
/// oversized bufferless triangle covering the viewport, handing the fragment
/// `@location(0) uv: vec2f` spanning `[0, 1]` across the visible area, Y already
/// flipped to wgpu convention (0 at the top). A fragment that only needs
/// `@builtin(position)` can ignore it (an unconsumed inter-stage output is
/// legal - wgpu validates only the consuming stage's inputs).
const FULLSCREEN_VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(1 - i32(in_vertex_index)) * 4.0;
    let y = f32(i32(in_vertex_index & 1u) * 2 - 1) * 4.0;
    out.clip_position = vec4f(x, y, 0.0, 1.0);
    out.uv = vec2f(x * 0.5 + 0.5, 1.0 - (y * 0.5 + 0.5));
    return out;
}
";

/// [`FULLSCREEN_VERTEX_WGSL`] parsed once for the process rather than once per
/// pass - the source is a constant, so every parse would produce the same module
/// (`naga::Module` is `Sync`, so one can be shared).
static FULLSCREEN_VERTEX_MODULE: LazyLock<Result<naga::Module>> =
    LazyLock::new(|| parse_wgsl_we_wrote(FULLSCREEN_VERTEX_WGSL, "the fullscreen vertex shader"));

/// A whole fullscreen pass from just a fragment shader, as a composite HirNode: a
/// blackbox with named, typed pins that appends its IrNodes into the caller's
/// graph (`expand_into`), rendering with the built-in bufferless-triangle
/// vertex stage into the connected color attachment. The required pins are
/// `pub` typed fields to connect directly; `new` reflects the fragment's entire
/// bind-group interface into one flat, name-addressed pin per shader entry - a
/// texture, a sampler, or an individual uniform-buffer field - reached through
/// the inherited `InputPinGroup::input_pin(name)`, exactly like an atomic
/// HirNode's pins:
///
/// ```ignore
/// let reads = TextureReads::ByName(vec![("t_diffuse".into(), accepts)]);
/// let mut pass = HirFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm, reads)?;
/// pass.color_attachment.connect(graph.add_node(color_attachment)?);
/// pass.input_pin("t_diffuse")?.connect(image)?; // a texture binding
/// pass.input_pin("brightness")?.connect(value)?; // a UBO field
/// let color = graph.add_node(pass)?;
/// ```
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirFullscreenPass {
    pub label: Option<String>,
    /// The pipeline's color target format, or the pin giving it - must match
    /// the connected attachment's image format, which is why `new` requires
    /// it: the caller decides both together (`ColorTarget`), and this HirNode
    /// can't validate the match itself.
    #[hir_node(pin_group)]
    color_target: FixedOrFromPinSlot<wgpu::TextureFormat>,
    /// What it outputs, an image of what its target stores.
    image_type: LeafType,
    /// How the fragment's output combines with what the attachment already
    /// holds. `None` replaces it - the usual case, and what a cleared
    /// `HirInitialColorAttachment` wants. `Some` blends, which is how a pass
    /// *accumulates* into an image it loaded (additive light accumulation over a
    /// G-buffer's composite target). Config rather than a pin: changing it
    /// rebuilds the pipeline, like every other `HirRenderPipeline` knob.
    pub blend: Option<wgpu::BlendState>,
    /// The target. `HirInitialColorAttachment` covers "fresh image, cleared";
    /// wire an `HirColorAttachment` by hand to load or reuse an image.
    pub color_attachment: InputPin<DtyColorAttachment>,
    /// One flat, name-addressed pin per shader entry, built by `new` from the
    /// reflected interface - callers go through the inherited `input_pin(name)`.
    /// Where each pin lands (a texture/sampler binding, or a field of a uniform
    /// buffer) is derived by `ShaderInterface::add_to_graph`, by matching its
    /// name against the interface - a pin carries only its name.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    fragment_wgsl: String,
    interface: ShaderInterface,
}

impl HirFullscreenPass {
    /// Reflects `fragment_wgsl`'s whole bind-group interface into named pins:
    /// one per texture binding (an image of any ValueType, or depth for `texture_depth_2d`),
    /// sampler binding, and uniform-buffer *field* (typed by the reflected
    /// type). Errs on a duplicate input name (e.g. a UBO field shadowing a
    /// binding), which would make `input_pin` lookups ambiguous, or on a shader
    /// that doesn't write exactly one color output. `texture_reads` says what
    /// each texture it samples reads, and errs when one is undeclared. The WGSL
    /// is ours: a user's goes through `parse_validated_wgsl` first.
    pub fn new(
        fragment_wgsl: &str,
        color_target: impl Into<ColorTarget>,
        texture_reads: TextureReads,
    ) -> Result<Self> {
        let color_target = color_target.into();
        let fragment_module = parse_wgsl_we_wrote(fragment_wgsl, "the fragment shader")?;
        verify_writes_a_single_color_output(&fragment_module)?;
        let vertex_module = FULLSCREEN_VERTEX_MODULE.as_ref().map_err(Error::clone)?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[
                (vertex_module, wgpu::ShaderStages::VERTEX),
                (&fragment_module, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
            texture_reads,
        )?;

        Ok(hir_fullscreen_pass_with_pins!({
            label: None,
            image_type: color_target.image_type()?,
            color_target: match color_target {
                ColorTarget::Format(format) => FixedOrFromPinSlot::Fixed { value: format },
                ColorTarget::FromPin { encoding, .. } => {
                    let mut pin = InputPin::new("color_target_encoding");
                    pin.connect(encoding);
                    FixedOrFromPinSlot::FromPin { encoding: pin }
                }
            },
            blend: None,
            inputs,
            fragment_wgsl: fragment_wgsl.to_owned(),
            interface,
        }))
    }

    /// Plugs each field of `block` into its uniform pin, what the field
    /// takes and stores declared first (`UboLayout::declare_field`): a
    /// `float` holding a time in seconds, a `vec4` a date.
    pub fn connect_uniform_block(&mut self, block: GlslUniformBlock) -> Result<()> {
        for field in block.fields {
            self.interface.declare_ubo_field(
                &mut self.inputs,
                &field.name,
                field.taken_value_type,
                field.encoding,
                field.role,
            )?;
            self.input_pin(&field.name)?.connect(field.producer)?;
        }
        Ok(())
    }

    /// Declares that its target holds `Radiance`: its output an image of it.
    /// Errs on a format that can't hold `Radiance`, or one known only at
    /// runtime, whose image type its `ColorTarget` gives.
    pub fn declare_radiance_target(&mut self) -> Result<()> {
        let FixedOrFromPinSlot::Fixed { value: format } = &self.color_target else {
            return Err(internal_error!(
                "a target encoded from a pin has the image type its `ColorTarget` gives"
            ));
        };
        self.image_type = radiance_image_type_of_format(*format)?;
        Ok(())
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("color", self.pin_type())]
    }
}

impl UniformFields for HirFullscreenPass {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]) {
        (&mut self.interface, &mut self.inputs)
    }
}

impl DynOutputNode for HirFullscreenPass {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::Leaf(self.image_type.clone())).into()
    }
}

impl TypedHirNode for HirFullscreenPass {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    /// Appends the pass's IrNodes (shader modules, layouts, UBOs, pipeline,
    /// render pass) into `graph`, returning the rendered image. All pins must be
    /// connected first: the shader-input producers are forwarded into the render
    /// pass's bindings here, and the UBO field pins move into their
    /// `HirUniformBuffer`.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let label_prefix = self
            .label
            .as_deref()
            .unwrap_or("Fullscreen Pass")
            .to_owned();

        let (layouts, bindings) = self
            .interface
            .add_to_graph(graph, self.inputs, &label_prefix)?;

        let pipeline = {
            let mut pipeline = HirRenderPipeline::new();
            let color_target = match &self.color_target {
                FixedOrFromPinSlot::Fixed { value: format } => ColorTarget::Format(*format),
                FixedOrFromPinSlot::FromPin { encoding } => ColorTarget::FromPin {
                    image_type: self.image_type.clone(),
                    encoding: encoding.require_producer()?,
                },
            };
            color_target.add_to(&mut pipeline, self.blend);
            pipeline
                .vertex_shader
                .connect(graph.add_node(HirShaderModule::wgsl(
                    FULLSCREEN_VERTEX_WGSL,
                    ShaderStage::Vertex,
                )));
            pipeline
                .fragment_shader
                .connect(graph.add_node(HirShaderModule::wgsl(
                    self.fragment_wgsl,
                    ShaderStage::Fragment,
                )));
            layouts.connect_to_render_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let render_pass = {
            let mut render_pass = HirRenderPass::new();
            render_pass.label = self.label;
            render_pass.pipeline.connect(pipeline);
            let color_attachment = self.color_attachment.require_producer()?;
            render_pass.add_color_attachment("color", color_attachment, self.image_type);
            // Bufferless: three vertices, no vertex or index buffer.
            render_pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
            render_pass.add_bindings(bindings)?;
            graph.add_node(render_pass)
        };
        render_pass.output_pin_named("color")
    }
}

/// This HirNode renders into exactly one image: it has a single required
/// `color_attachment` pin, one colour target, no depth pin at all, and one
/// `"color"` output. So a shader writing a different number of color outputs
/// cannot be represented, and saying so here beats a wgpu validation failure at
/// draw time. Multiple targets, and depth-only passes, are `HirMeshPass`'s job.
// TODO(Compiler) a bufferless pass writing only depth (a fullscreen depth fill)
// is inexpressible: this HirNode would need a depth-stencil pin and an optional
// color side before the zero-output case could be allowed through.
fn verify_writes_a_single_color_output(fragment_module: &naga::Module) -> Result<()> {
    let outputs = reflect_fragment_outputs(fragment_module)?;
    match outputs.as_slice() {
        [output] if output.location == 0 => Ok(()),
        [output] => Err(internal_error!(
            "the fragment shader writes its color output at @location({}), but a fullscreen pass renders into a single attachment at @location(0)",
            output.location
        )),
        [] => Err(internal_error!(
            "the fragment shader writes no color output, but a fullscreen pass renders into one - use HirMeshPass for a depth-only pass"
        )),
        outputs => Err(internal_error!(
            "the fragment shader writes {} color outputs, but a fullscreen pass renders into a single attachment - use HirMeshPass for multiple targets",
            outputs.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::{HirConstantSampler, HirInitialColorAttachment, NO_ANISOTROPY};
    use crate::hir_graph::HirGraph;
    use crate::image::{HirLoadImage, flat_color_image};
    use crate::ir::HirFlatImage;
    use crate::test_utils::{codegen_blocking, compile_blocking};
    use runtime::operations::prelude::Executable;
    use runtime::operations::prelude::{
        ConstantIndex, DtyImageSize, MipmapMode, Operand, Operation, SamplerAddressModes,
        SamplerFilter,
    };
    use slots::prelude::Direction3DValue;
    use slots::prelude::{
        ColorValue, ImageEncodingValue, NumberValue, PathValue, Value, Vector4Value,
    };
    use slots::{
        AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, Backdrop, ColorAccepts, ColorParts,
        ColorRange, ColorSpace, ColorStorage, CoordinateSpace, DirectionStorage, Encoding,
        FloatWidth, NormalizedWidth, Part, RadianceToColor,
    };
    use utils::Result;

    /// What the shaders under test read of the images fed to them: their raw
    /// sRGB.
    fn srgb() -> Accepts {
        Accepts::only(Encoding::SRGB_U8_STRAIGHT)
    }

    const FRAGMENT_WITH_UBO: &str = r"
struct Params { brightness: f32, tint: vec4f };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_diffuse: texture_2d<f32>;
@group(0) @binding(2) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv) * params.tint * params.brightness;
}
";

    /// The whole reflected interface flattens to one name-addressed pin set:
    /// bindings by their global name, UBO members by their field name, each
    /// typed from the shader.
    #[test]
    fn reflects_bindings_and_ubo_fields_into_typed_pins() {
        let pass = HirFullscreenPass::new(
            FRAGMENT_WITH_UBO,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::All(srgb()),
        )
        .unwrap();
        let names_and_types: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.pin_type().into_data_type().unwrap()))
            .collect();
        assert_eq!(
            names_and_types,
            vec![
                ("color_attachment", DataType::COLOR_ATTACHMENT),
                ("brightness", DataType::NUMBER),
                ("tint", DataType::VECTOR4),
                ("t_diffuse", DataType::ANY_IMAGE),
                ("s_diffuse", DataType::SAMPLER),
            ]
        );
    }

    #[test]
    fn input_pin_with_an_undeclared_name_errs() {
        let mut pass = HirFullscreenPass::new(
            FRAGMENT_WITH_UBO,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::All(srgb()),
        )
        .unwrap();
        assert!(pass.input_pin("undeclared").is_err());
    }

    /// A wrongly-typed producer fails at connect time (the pin's standard
    /// `DataType` check), not at codegen.
    #[test]
    fn wrongly_typed_producer_errs_at_connect_time() {
        let mut pass = HirFullscreenPass::new(
            FRAGMENT_WITH_UBO,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::All(srgb()),
        )
        .unwrap();
        let image_producer =
            OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), DataType::COLOR_IMAGE);
        assert!(
            pass.input_pin("s_diffuse")
                .unwrap()
                .connect(image_producer)
                .is_err()
        );
    }

    /// A UBO field named like a binding would silently shadow it in the flat
    /// namespace, so `new` refuses it.
    #[test]
    fn ubo_field_colliding_with_a_binding_name_errs() {
        assert!(
            HirFullscreenPass::new(
                r"
struct Params { t_diffuse: f32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_diffuse: texture_2d<f32>;

@fragment
fn main() -> @location(0) vec4f { return vec4f(params.t_diffuse); }
",
                wgpu::TextureFormat::Rgba8Unorm,
                TextureReads::All(srgb()),
            )
            .is_err()
        );
    }

    /// The UBO path end-to-end: field pins move into an `HirUniformBuffer` and
    /// the appended pass codegens.
    #[test]
    fn ubo_fragment_builds_a_graph_that_codegens() {
        let mut graph = IrGraph::new();

        let image = {
            let mut load = HirLoadImage::new();
            load.path
                .connect(graph.add_node(HirConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load).unwrap()
        };
        let sampler = {
            let mut sampler = HirSampler::new();
            let linear = graph.add_node(HirConstant::new(SamplerFilter::Linear));
            sampler.magnification.connect(linear);
            sampler.minification.connect(linear);
            sampler
                .mipmap_mode
                .connect(graph.add_node(HirConstant::new(MipmapMode::Off)));
            graph.add_node(sampler)
        };

        let render_size = graph.test_render_size_parameter();
        let pass = {
            let mut pass = HirFullscreenPass::new(
                FRAGMENT_WITH_UBO,
                wgpu::TextureFormat::Rgba8Unorm,
                TextureReads::All(srgb()),
            )
            .unwrap();
            let mut attachment =
                HirInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            pass.color_attachment
                .connect(graph.add_node(attachment).unwrap());
            pass.input_pin("t_diffuse").unwrap().connect(image).unwrap();
            pass.input_pin("s_diffuse")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("brightness")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(NumberValue(0.5))))
                .unwrap();
            pass.input_pin("tint")
                .unwrap()
                .connect(graph.add_node(HirConstant::new(Vector4Value(glam::DVec4::ONE))))
                .unwrap();
            graph.add_node(pass).unwrap()
        };
        graph.set_output(pass);

        assert!(codegen_blocking(&graph).is_ok());
    }

    /// How many mip chains the executable makes for a chain of passes sampling
    /// one image, each with its sample call and its sampler's mode.
    fn mip_chain_count(passes: &[(&str, MipmapMode)]) -> usize {
        let mut graph = HirGraph::new();
        let image = {
            let mut load = HirLoadImage::new();
            load.path
                .connect(graph.add_node(HirConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load)
        };
        let render_size = graph.render_size();
        let mut previous = None;
        for (sample, mode) in passes {
            let fragment = format!(
                r"
@group(0) @binding(0) var t_image: texture_2d<f32>;
@group(0) @binding(1) var s_image: sampler;
@group(0) @binding(2) var t_previous: texture_2d<f32>;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {{
    return {sample} + textureLoad(t_previous, vec2i(0), 0);
}}
"
            );
            let sampler = {
                let mut sampler = HirSampler::new();
                let linear = graph.add_node(HirConstant::new(SamplerFilter::Linear));
                sampler.magnification.connect(linear);
                sampler.minification.connect(linear);
                sampler
                    .mipmap_mode
                    .connect(graph.add_node(HirConstant::new(*mode)));
                graph.add_node(sampler)
            };
            let mut attachment =
                HirInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            let attachment = graph.add_node(attachment);
            let mut pass = HirFullscreenPass::new(
                &fragment,
                wgpu::TextureFormat::Rgba8Unorm,
                TextureReads::All(srgb()),
            )
            .unwrap();
            pass.color_attachment.connect(attachment);
            pass.input_pin("t_image")
                .unwrap()
                .connect(image.clone())
                .unwrap();
            pass.input_pin("s_image").unwrap().connect(sampler).unwrap();
            pass.input_pin("t_previous")
                .unwrap()
                .connect(previous.unwrap_or_else(|| image.clone()))
                .unwrap();
            previous = Some(graph.add_node(pass));
        }
        graph.set_output(previous.expect("at least one pass"));
        let executable = compile_blocking(Box::new(graph)).unwrap();
        executable
            .entry_function()
            .code
            .operations
            .iter()
            .filter(|op| matches!(op, Operation::Mipmapped(_)))
            .count()
    }

    /// Placing the mip chain is the behavior here: only a sample that may
    /// read above level 0, through a sampler that lets it, gets one, and an
    /// image sampled so by two passes gets one chain, which a pass reading
    /// its level 0 binds too.
    #[test]
    fn a_texture_gets_a_mip_chain_only_where_the_shader_reads_its_levels() {
        let automatic = "textureSample(t_image, s_image, uv)";
        let level_zero = "textureSampleLevel(t_image, s_image, uv, 0.0)";
        assert_eq!(mip_chain_count(&[(automatic, MipmapMode::Linear)]), 1);
        assert_eq!(mip_chain_count(&[(automatic, MipmapMode::Off)]), 0);
        assert_eq!(mip_chain_count(&[(level_zero, MipmapMode::Linear)]), 0);
        assert_eq!(
            mip_chain_count(&[
                (level_zero, MipmapMode::Linear),
                (automatic, MipmapMode::Linear),
                (automatic, MipmapMode::Nearest),
            ]),
            1
        );
    }

    /// An unplugged shader input is caught by `expand_into` (its producer is
    /// forwarded there, so it can't wait for codegen).
    #[test]
    fn unplugged_shader_input_errs_at_add_to_graph() {
        let mut graph = IrGraph::new();
        let render_size = graph.test_render_size_parameter();
        let mut pass = HirFullscreenPass::new(
            FRAGMENT_WITH_UBO,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::All(srgb()),
        )
        .unwrap();
        let mut attachment = HirInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
        pass.color_attachment
            .connect(graph.add_node(attachment).unwrap());
        assert!(graph.add_node(pass).is_err());
    }

    /// Every texture a shader samples accepts what its pass declares: a pass
    /// declaring nothing for one, or something for a texture the shader does
    /// not sample, is refused.
    #[test]
    fn a_pass_declares_what_each_texture_it_samples_accepts() {
        let new = |reads| {
            HirFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm, reads)
        };
        assert!(new(TextureReads::NONE).is_err());
        let srgb = |name: &str| (name.to_owned(), srgb());
        assert!(new(TextureReads::ByName(vec![srgb("t_diffuse")])).is_ok());
        assert!(
            new(TextureReads::ByName(vec![
                srgb("t_diffuse"),
                srgb("t_stale")
            ]))
            .is_err()
        );
    }

    /// A texture read above level 0 gets one mip chain, built in the encoding
    /// its pass accepts: of one flat sRGB image, a pass reading it as linear
    /// light gets a chain in linear light and no conversion besides - its
    /// alpha removed for one reading a colour without alpha - one reading it
    /// as it is stored a chain in sRGB.
    #[test]
    fn a_mip_chain_is_built_in_the_encoding_its_reader_accepts() {
        let linear = |alpha| Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha,
        };
        for accepted in [
            linear(AlphaEncoding::Premultiplied),
            linear(AlphaEncoding::Opaque),
            Encoding::SRGB_U8_STRAIGHT,
        ] {
            let executable =
                compile_reading(red_image, Accepts::only(accepted), MipmapMode::Linear).unwrap();
            let operations = &executable.entry_function().code.operations;
            let mipmapped: Vec<_> = operations
                .iter()
                .filter_map(|operation| match operation {
                    Operation::Mipmapped(mipmapped) => Some(mipmapped),
                    _ => None,
                })
                .collect();
            assert_eq!(mipmapped.len(), 1);
            assert_eq!(
                constant_encoding(&executable, mipmapped[0].target.from),
                accepted
            );
            assert!(
                !operations
                    .iter()
                    .any(|operation| matches!(operation, Operation::ConvertImage(_)))
            );
        }
    }

    /// A pass reading a colour without alpha removes it as it declares,
    /// compositing over black unless it says to drop it: in the conversion
    /// before it, and in the mip chain it reads above level 0.
    #[test]
    fn alpha_is_removed_as_its_reader_declares() {
        let without_alpha = |alpha_removal| {
            Accepts::Color(ColorAccepts {
                color: Some(ColorParts {
                    spaces: Part::List(vec![ColorSpace::LinearSrgb]),
                    alphas: Part::List(vec![AlphaEncoding::Opaque]),
                    widths: Part::List(vec![NormalizedWidth::F16]),
                    range: AcceptedRange::Overshoot,
                }),
                radiance: None,
                alpha_removal,
                radiance_to_color: RadianceToColor::default(),
            })
        };
        for alpha_removal in [
            AlphaRemoval::CompositeOver(Backdrop::BLACK),
            AlphaRemoval::Drop,
        ] {
            let converted =
                compile_reading(red_image, without_alpha(alpha_removal), MipmapMode::Off).unwrap();
            let conversion = converted
                .entry_function()
                .code
                .operations
                .iter()
                .find_map(|operation| match operation {
                    Operation::ConvertImage(conversion) => Some(conversion),
                    _ => None,
                })
                .unwrap();
            assert_eq!(conversion.losses.alpha, alpha_removal);
            let mipmapped =
                compile_reading(red_image, without_alpha(alpha_removal), MipmapMode::Linear)
                    .unwrap();
            let chain = mipmapped
                .entry_function()
                .code
                .operations
                .iter()
                .find_map(|operation| match operation {
                    Operation::Mipmapped(chain) => Some(chain),
                    _ => None,
                })
                .unwrap();
            assert_eq!(chain.losses.alpha, alpha_removal);
        }
    }

    /// A normal map stored mapped into 8 bits, read by a pass accepting
    /// directions as floats, is converted to them: the shader never unmaps it.
    #[test]
    fn a_mapped_normal_map_is_converted_to_the_directions_its_reader_accepts() {
        let floats = Encoding::Direction3D {
            storage: DirectionStorage::Float(FloatWidth::F16),
            space: CoordinateSpace::Tangent,
        };
        let executable =
            compile_reading(mapped_normal_map, Accepts::only(floats), MipmapMode::Off).unwrap();
        let conversion = executable
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::ConvertImage(conversion) => Some(conversion),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            constant_encoding(&executable, conversion.target.from),
            floats
        );
    }

    /// An image of one ValueType bound where a pass reads another is our wiring
    /// bug, refused when compiling: no conversion turns a colour into
    /// directions.
    #[test]
    fn an_image_of_another_kind_is_refused() {
        let floats = Encoding::Direction3D {
            storage: DirectionStorage::Float(FloatWidth::F16),
            space: CoordinateSpace::Tangent,
        };
        assert!(compile_reading(red_image, Accepts::only(floats), MipmapMode::Off).is_err());
    }

    fn red_image(
        graph: &mut HirGraph,
        size: OutputPin<DtyImageSize>,
    ) -> OutputPin<TypedAtConstruction> {
        flat_color_image(graph, size, ColorValue::new(1., 0., 0., 1.)).into_output_pin()
    }

    fn mapped_normal_map(
        graph: &mut HirGraph,
        size: OutputPin<DtyImageSize>,
    ) -> OutputPin<TypedAtConstruction> {
        let mut image = HirFlatImage::new(Encoding::Direction3D {
            storage: DirectionStorage::Mapped(NormalizedWidth::U8),
            space: CoordinateSpace::Tangent,
        })
        .unwrap();
        image
            .value
            .connect(graph.add_node(HirConstant::new(Direction3DValue(glam::DVec3::Z))))
            .unwrap();
        image.size.connect(size);
        graph.add_node(image).into_output_pin()
    }

    /// `FRAGMENT_WITH_UBO` sampling the image `image` makes through a sampler
    /// of `mipmap_mode`, its texture accepting `accepts`, compiled.
    fn compile_reading(
        image: fn(&mut HirGraph, OutputPin<DtyImageSize>) -> OutputPin<TypedAtConstruction>,
        accepts: Accepts,
        mipmap_mode: MipmapMode,
    ) -> Result<Executable> {
        let mut graph = HirGraph::new();
        let render_size = graph.render_size();
        let image = image(&mut graph, render_size);
        let mut attachment = HirInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
        let mut pass = HirFullscreenPass::new(
            FRAGMENT_WITH_UBO,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::ByName(vec![("t_diffuse".to_owned(), accepts)]),
        )?;
        pass.color_attachment.connect(graph.add_node(attachment));
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?
            .connect(graph.add_node(HirConstantSampler::new(
                SamplerFilter::Linear,
                mipmap_mode,
                NO_ANISOTROPY,
                SamplerAddressModes::default(),
            )))?;
        pass.input_pin("brightness")?
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))?;
        pass.input_pin("tint")?
            .connect(graph.add_node(HirConstant::new(Vector4Value(glam::DVec4::ONE))))?;
        let pass = graph.add_node(pass);
        graph.set_output(pass);
        compile_blocking(Box::new(graph))
    }

    /// The encoding the constant `operand` holds.
    fn constant_encoding(executable: &Executable, operand: Operand) -> Encoding {
        let Operand::Constant(ConstantIndex(index)) = operand else {
            panic!("a constant, not {operand:?}");
        };
        match executable.entry_function().code.constants.get(index) {
            Some(Value::ImageEncoding(ImageEncodingValue(encoding))) => *encoding,
            other => panic!("an image encoding, not {other:?}"),
        }
    }
}
