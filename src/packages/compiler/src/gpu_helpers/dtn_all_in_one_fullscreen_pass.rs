use crate::data_graph::{DataNode, *};
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::{ShaderInterface, reflect_fragment_outputs};
use runtime::operations::prelude::{
    DataType, DtyColorAttachment, DtyImage, DtyImageSize, ShaderStage,
};
use runtime::operations::wgpu;
use std::sync::LazyLock;
use utils::Result;
use values::prelude::UintValue;

/// The vertex stage every `DtnAllInOneFullscreenPass` pairs its fragment with. Draws one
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
/// pass - the source is a constant, so every parse would produce the same module.
static FULLSCREEN_VERTEX_MODULE: LazyLock<std::result::Result<naga::Module, String>> =
    LazyLock::new(|| {
        naga::front::wgsl::parse_str(FULLSCREEN_VERTEX_WGSL)
            .map_err(|error| format!("the fullscreen vertex shader does not compile: {error}"))
    });

/// A whole fullscreen pass from just a fragment shader, as a composite node: a
/// blackbox with named, typed pins that appends its IR nodes into the caller's
/// graph (`expand_into`), rendering with the built-in bufferless-triangle
/// vertex stage into the connected color attachment. The required pins are
/// `pub` typed fields to connect directly; `new` reflects the fragment's entire
/// bind-group interface into one flat, name-addressed pin per shader entry - a
/// texture, a sampler, or an individual uniform-buffer field - reached through
/// the inherited `DataNode::input_pin(name)`, exactly like an atomic node's pins:
///
/// ```ignore
/// let mut pass = DtnAllInOneFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm)?;
/// pass.render_size.connect(render_size);
/// pass.color_attachment.connect(graph.add_node(color_attachment)?);
/// pass.input_pin("t_diffuse")?.connect(image)?; // a texture binding
/// pass.input_pin("brightness")?.connect(value)?; // a UBO field
/// let color = graph.add_node(pass)?;
/// ```
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnAllInOneFullscreenPass {
    pub label: Option<String>,
    /// The pipeline's color target format - must match the connected
    /// attachment's image format, which is why `new` requires it: the caller
    /// decides both together, and this node can't validate the match itself.
    color_format: wgpu::TextureFormat,
    /// How the fragment's output combines with what the attachment already
    /// holds. `None` replaces it - the usual case, and what a cleared
    /// `DtnInitialColorAttachment` wants. `Some` blends, which is how a pass
    /// *accumulates* into an image it loaded (additive light accumulation over a
    /// G-buffer's composite target). Config rather than a pin: changing it
    /// rebuilds the pipeline, like every other `DtnRenderPipeline` knob.
    pub blend: Option<wgpu::BlendState>,
    pub render_size: InputPin<DtyImageSize>,
    /// The target. `DtnInitialColorAttachment` covers "fresh image, cleared";
    /// wire an `DtnColorAttachment` by hand to load or reuse an image.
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

impl DtnAllInOneFullscreenPass {
    /// Reflects `fragment_wgsl`'s whole bind-group interface into named pins:
    /// one per texture binding (`DtyImage`, or depth for `texture_depth_2d`),
    /// sampler binding, and uniform-buffer *field* (typed by the reflected
    /// type). Errs on a duplicate input name (e.g. a UBO field shadowing a
    /// binding), which would make `input_pin` lookups ambiguous, or on a shader
    /// that doesn't write exactly one color output.
    pub fn new(fragment_wgsl: &str, color_format: wgpu::TextureFormat) -> Result<Self> {
        let fragment_module = naga::front::wgsl::parse_str(fragment_wgsl)
            .map_err(|error| format!("the fragment shader does not compile: {error}"))?;
        verify_writes_a_single_color_output(&fragment_module)?;
        let vertex_module = FULLSCREEN_VERTEX_MODULE.as_ref().map_err(String::clone)?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[
                (vertex_module, wgpu::ShaderStages::VERTEX),
                (&fragment_module, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
        )?;

        Ok(dtn_all_in_one_fullscreen_pass_with_pins!({
            label: None,
            color_format,
            blend: None,
            inputs,
            fragment_wgsl: fragment_wgsl.to_owned(),
            interface,
        }))
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("color", DataType::Image)]
    }
}

impl TypedDataNode for DtnAllInOneFullscreenPass {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends the pass's IR nodes (shader modules, layouts, bind groups, UBOs,
    /// pipeline, render pass) into `graph`, returning the rendered image. All
    /// pins must be connected first: the shader-input producers are forwarded
    /// into the bind groups here, the UBO field pins move into their
    /// `DtnUniformBuffer`, and `render_size` moves into the render pass.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let label_prefix = self
            .label
            .as_deref()
            .unwrap_or("Fullscreen Pass")
            .to_owned();

        // A render pass writes through attachments, never storage textures, so
        // the reflected storage list is always empty here.
        let (layouts, bind_groups, _) =
            self.interface
                .add_to_graph(graph, self.inputs, &label_prefix)?;

        let pipeline = {
            let mut pipeline = DtnRenderPipeline::new();
            pipeline.color_targets = vec![wgpu::ColorTargetState {
                format: self.color_format,
                blend: self.blend,
                write_mask: wgpu::ColorWrites::ALL,
            }];
            pipeline
                .vertex_shader
                .connect(graph.add_node(DtnShaderModule::wgsl(
                    FULLSCREEN_VERTEX_WGSL,
                    ShaderStage::Vertex,
                )));
            pipeline
                .fragment_shader
                .connect(graph.add_node(DtnShaderModule::wgsl(
                    self.fragment_wgsl,
                    ShaderStage::Fragment,
                )));
            layouts.connect_to_render_pipeline(&mut pipeline);
            graph.add_node(pipeline)
        };

        let render_pass = {
            let mut render_pass = DtnRenderPass::new();
            render_pass.label = self.label;
            render_pass.pipeline.connect(pipeline);
            render_pass.render_size = self.render_size;
            let color_attachment = self
                .color_attachment
                .producer()
                .ok_or("the 'color_attachment' pin is unplugged - connect it before expand_into")?;
            render_pass.add_color_attachment("color", color_attachment);
            // Bufferless: three vertices, no vertex or index buffer.
            render_pass
                .vertex_end
                .connect(graph.add_node(DtnConstant::new(UintValue(3))));
            for (group_index, bind_group) in bind_groups {
                render_pass.add_bind_group(group_index, bind_group);
            }
            graph.add_node(render_pass)
        };
        render_pass
            .output_pin_named("color")?
            .try_typed::<DtyImage>()
    }
}

/// This node renders into exactly one image: it has a single required
/// `color_attachment` pin, one `color_format`, no depth pin at all, and one
/// `"color"` output. So a shader writing a different number of color outputs
/// cannot be represented, and saying so here beats a wgpu validation failure at
/// draw time. Multiple targets, and depth-only passes, are `DtnAllInOneMeshPass`'s job.
// TODO(Compiler) a bufferless pass writing only depth (a fullscreen depth fill)
// is inexpressible: this node would need a depth-stencil pin and an optional
// color side before the zero-output case could be allowed through.
fn verify_writes_a_single_color_output(fragment_module: &naga::Module) -> Result<()> {
    let outputs = reflect_fragment_outputs(fragment_module)?;
    match outputs.as_slice() {
        [output] if output.location == 0 => Ok(()),
        [output] => Err(format!(
            "the fragment shader writes its color output at @location({}), but a fullscreen pass renders into a single attachment at @location(0)",
            output.location
        )
        .into()),
        [] => Err(
            "the fragment shader writes no color output, but a fullscreen pass renders into one - use DtnAllInOneMeshPass for a depth-only pass".into(),
        ),
        outputs => Err(format!(
            "the fragment shader writes {} color outputs, but a fullscreen pass renders into a single attachment - use DtnAllInOneMeshPass for multiple targets",
            outputs.len()
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::DtnInitialColorAttachment;
    use crate::image::DtnLoadImage;
    use runtime::operations::prelude::{MipmapMode, SamplerFilter};
    use values::prelude::{ColorValue, FloatValue, PathValue, Vec4Value};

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
        let pass =
            DtnAllInOneFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm)
                .unwrap();
        let names_and_types: Vec<(&str, DataType)> = pass
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.data_type()))
            .collect();
        assert_eq!(
            names_and_types,
            vec![
                ("render_size", DataType::ImageSize),
                ("color_attachment", DataType::ColorAttachment),
                ("brightness", DataType::Float),
                ("tint", DataType::Vec4),
                ("t_diffuse", DataType::Image),
                ("s_diffuse", DataType::Sampler),
            ]
        );
    }

    #[test]
    fn input_pin_with_an_undeclared_name_errs() {
        let mut pass =
            DtnAllInOneFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm)
                .unwrap();
        assert!(pass.input_pin("undeclared").is_err());
    }

    /// A wrongly-typed producer fails at connect time (the pin's standard
    /// `DataType` check), not at codegen.
    #[test]
    fn wrongly_typed_producer_errs_at_connect_time() {
        let mut pass =
            DtnAllInOneFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm)
                .unwrap();
        let image_producer =
            OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), DataType::Image);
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
            DtnAllInOneFullscreenPass::new(
                r"
struct Params { t_diffuse: f32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_diffuse: texture_2d<f32>;

@fragment
fn main() -> @location(0) vec4f { return vec4f(params.t_diffuse); }
",
                wgpu::TextureFormat::Rgba8Unorm,
            )
            .is_err()
        );
    }

    /// The UBO path end-to-end: field pins move into an `DtnUniformBuffer` and
    /// the appended pass codegens.
    #[test]
    fn ubo_fragment_builds_a_graph_that_codegens() {
        let mut graph = IrGraph::new();

        let image = {
            let mut load = DtnLoadImage::new();
            load.path
                .connect(graph.add_node(DtnConstant::new(PathValue::new("dummy.png"))));
            graph.add_node(load).unwrap()
        };
        let sampler = {
            let mut sampler = DtnSampler::new();
            let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
            sampler.magnification.connect(linear);
            sampler.minification.connect(linear);
            sampler
                .mipmap_mode
                .connect(graph.add_node(DtnConstant::new(MipmapMode::Off)));
            graph.add_node(sampler)
        };

        let render_size = graph.add_node(DtnRenderSize);
        let pass = {
            let mut pass =
                DtnAllInOneFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm)
                    .unwrap();
            pass.render_size.connect(render_size);
            let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.))));
            pass.color_attachment
                .connect(graph.add_node(attachment).unwrap());
            pass.input_pin("t_diffuse").unwrap().connect(image).unwrap();
            pass.input_pin("s_diffuse")
                .unwrap()
                .connect(sampler)
                .unwrap();
            pass.input_pin("brightness")
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(FloatValue(0.5))))
                .unwrap();
            pass.input_pin("tint")
                .unwrap()
                .connect(graph.add_node(DtnConstant::new(Vec4Value(glam::Vec4::ONE))))
                .unwrap();
            graph.add_node(pass).unwrap()
        };
        graph.set_output(pass);

        assert!(codegen(&graph).is_ok());
    }

    /// An unplugged shader input is caught by `expand_into` (its producer is
    /// forwarded there, so it can't wait for codegen).
    #[test]
    fn unplugged_shader_input_errs_at_add_to_graph() {
        let mut graph = IrGraph::new();
        let render_size = graph.add_node(DtnRenderSize);
        let mut pass =
            DtnAllInOneFullscreenPass::new(FRAGMENT_WITH_UBO, wgpu::TextureFormat::Rgba8Unorm)
                .unwrap();
        pass.render_size.connect(render_size);
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.))));
        pass.color_attachment
            .connect(graph.add_node(attachment).unwrap());
        assert!(graph.add_node(pass).is_err());
    }
}
