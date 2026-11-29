//! A Shadertoy shader (`mainImage`) as a DataNode, [`DtnShadertoy`], a call of
//! the shader compiled with the graph; not yet a `SceneFormat`.

use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode, TypedDataNode};
use compiler::image::rendered_image_slot;
use compiler::ir::{DtnCall, DtnConstant, IrGraph, UpdateRate, argument_pin};
use compiler::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec, TypedAtConstruction};
use compiler::{BuiltinUniform, Callee, GlslUniformBlock, RoleProducers, builtin_roles_read};
use runtime::operations::{
    prelude::{
        DataType, DtyColorImage, DtyImageSize, MipmapMode, SamplerAddressModes, SamplerFilter,
    },
    wgpu,
};
use slots::prelude::{ColorValue, Vector4Value};
use slots::{BoundTypes, Encoding, FloatWidth, Produces, SimpleType};
use slots::{InheritedRole, InputSlot, InputSlotContract, Interface, SlotId};
use std::collections::HashSet;
use std::sync::Arc;
use tasks::TaskContext;
use utils::{OptionExt, Result};

use compiler::gpu_helpers::{
    ColorTarget, DtnConstantSampler, DtnFullscreenPass, NO_ANISOTROPY, TextureReads,
};
use shader_utils::{
    ForeignGlslFixes, InitializerScope, VaryingRewrite, alias_images_as_samplers,
    apply_foreign_glsl_fixes, ast, foreign_image_accepts, glsl_to_naga_module, naga_module_to_wgsl,
    sampler_binding_name, texture_2d_declarations, texture_binding_name, unshadowed_variables_read,
};

/// The uniform block the Shadertoy codegen declares. Emitted into the GLSL, then
/// reflected back out of the compiled fragment by `DtnFullscreenPass`,
/// which turns each field into a pin the uniform producers connect to by name.
const UBO_NAME: &str = "_coollab_UniformBufferObject";
const BIND_GROUP_INDEX: u32 = 0;
/// What a Shadertoy reading no channel renders into.
const GENERATOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The images a Shadertoy reads, by their Shadertoy names, in order.
const CHANNELS: [&str; 4] = ["iChannel0", "iChannel1", "iChannel2", "iChannel3"];

/// The builtins a Shadertoy reads, by their Shadertoy names.
const SHADERTOY_BUILTINS: &[(BuiltinUniform, &str)] = &[
    (BuiltinUniform::Time, "iTime"),
    (BuiltinUniform::TimeDelta, "iTimeDelta"),
    (BuiltinUniform::FrameRate, "iFrameRate"),
    (BuiltinUniform::FrameIndex, "iFrame"),
    (BuiltinUniform::Date, "iDate"),
];

/// A Shadertoy-style shader (a `mainImage(out vec4, in vec2)` GLSL fragment) as
/// a DataNode: its pins are the channels it reads (`channel_0` for
/// `iChannel0`...), then the roles it reads (the render size, the date for
/// `iDate`, the clock for `iTime`/`iFrame`/...), which its graph forwards;
/// one image output.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnShadertoy {
    label: String,
    shader_code: String,
    /// What it takes and gives, read from what its code reads.
    interface: Interface,
    /// One per input of its interface, in order.
    inputs: Vec<InputPin<TypedAtConstruction>>,
    output: OutputPinSpec,
}

impl DtnShadertoy {
    /// Errs when `shader_code` does not parse: its pins depend on what it
    /// reads.
    pub fn new(shader_code: impl Into<String>) -> Result<Self> {
        let shader_code = shader_code.into();
        let interface = interface_of(&variables_read(&shader_code)?)?;
        let inputs = (interface.inputs.iter())
            .map(|slot| argument_pin(slot, &BoundTypes::default()))
            .collect::<Result<_>>()?;
        let output = {
            let slot =
                (interface.outputs.first()).internal_context("a Shadertoy outputs its image")?;
            OutputPinSpec::new(
                slot.contract.id.as_str(),
                DataType::Slot(slot.contract.bound_type(&BoundTypes::default())?),
            )
            .with_produces(slot.contract.bound_leaf_produces(&BoundTypes::default())?)
        };
        Ok(Self {
            label: "Shadertoy".to_owned(),
            shader_code,
            interface,
            inputs,
            output,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![self.output.clone()]
    }
}

fn parse_and_adapt_shadertoy_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    let mut translation_unit = ast::parse(raw_code)?;

    apply_foreign_glsl_fixes(
        &mut translation_unit,
        stage,
        ForeignGlslFixes {
            opengl_to_vulkan: true,
            rewrite_varyings: VaryingRewrite::Skip,
            strip_unknown_uniforms: true,
            flip_y: true,
        },
    )?;

    Ok(translation_unit)
}

/// The variables the shader reads that it does not declare: the builtins
/// (`iTime`, `iDate`...) and the channels its host provides.
fn variables_read(shader_code: &str) -> Result<HashSet<String>> {
    let fragment_unit = parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
    Ok(unshadowed_variables_read(&fragment_unit))
}

/// The channels the shader reads, by their Shadertoy names, in order.
fn channels_read(variables_read: &HashSet<String>) -> Vec<String> {
    (CHANNELS.iter())
        .filter(|channel| variables_read.contains(**channel))
        .map(|channel| (*channel).to_owned())
        .collect()
}

/// The id of the slot the channel `channel` (`iChannel0`) is passed through.
fn channel_slot_id(channel: &str) -> Result<SlotId> {
    let index = channel.trim_start_matches("iChannel");
    SlotId::new(format!("channel_{index}"))
}

/// The inherited roles the shader reads: it always renders at the render
/// size, and its builtins read theirs (the date through `iDate`).
fn roles_read(variables_read: &HashSet<String>) -> Vec<InheritedRole> {
    let mut roles = vec![InheritedRole::render_size()];
    roles.extend(builtin_roles_read(variables_read, SHADERTOY_BUILTINS));
    roles
}

/// A shader reading `variables_read`: one input per channel it reads, then
/// one per role, the image it renders out.
fn interface_of(variables_read: &HashSet<String>) -> Result<Interface> {
    let channels = channels_read(variables_read);
    // Shadertoy shaders output `Color`s: in the join of what their channels
    // received, as an ISF filter, stored as they come in a generator's 8
    // bits.
    let mut interface = if channels.is_empty() {
        let (image_type, encoding) = rendered_image_slot(GENERATOR_FORMAT)?;
        Interface::image_generator(image_type, Produces::Fixed(encoding))?
    } else {
        let ids = (channels.iter())
            .map(|channel| channel_slot_id(channel))
            .collect::<Result<Vec<_>>>()?;
        let mut interface =
            Interface::image_generator(SimpleType::COLOR_IMAGE, Produces::Join(ids.clone()))?;
        for (channel, id) in channels.iter().zip(ids) {
            // A `Color` in sRGB with straight alpha, at any width (Shadertoy
            // shaders were written for display-referred values): `Radiance`
            // wired in is shown as a `Color` first, tonemapped by default.
            let mut slot = InputSlot::new(InputSlotContract::new(
                id,
                SimpleType::COLOR_IMAGE,
                foreign_image_accepts(),
            ));
            slot.label = Some(channel.clone());
            interface.inputs.push(slot);
        }
        interface
    };
    for role in roles_read(variables_read) {
        interface.inputs.push(InputSlot::of_inherited_role(role));
    }
    interface.signature().verify()?;
    Ok(interface)
}

fn add_builtin_shadertoy_uniforms(
    variables_read: &HashSet<String>,
    roles: &RoleProducers,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut DataGraph,
) -> Result<()> {
    // TODO(Shadertoy) support all these inputs:
    // uniform float     iChannelTime[4];       // channel playback time (in seconds)
    // uniform vec3      iChannelResolution[4]; // channel resolution (in pixels)
    // uniform vec4      iMouse;                // mouse pixel coords. xy: current (if MLB down), zw: click
    // uniform samplerCube iChannel0..3;        // a cube map input channel
    // uniform float     iSampleRate;           // sound sample rate (i.e., 44100)

    uniform_block.add_builtins(variables_read, SHADERTOY_BUILTINS, roles)?;

    if variables_read.contains("iMouse") {
        let producer = graph.add_node(DtnConstant::new(Vector4Value::new(0., 0., 0., 0.)));
        uniform_block.add_field(Encoding::Vector4(FloatWidth::F32), "iMouse", producer, None)?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // Its `vec2` stores the `ImageSize`, which the compiler converts.
        uniform_block.add_field(
            Encoding::Vector2(FloatWidth::F32), // TODO(Shadertoy) should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            roles.required::<DtyImageSize>(&InheritedRole::render_size())?,
            None,
        )?;
    }
    Ok(())
}

/// The fragment shader running `fragment_code`'s `mainImage`, reading the
/// uniform block declaring `ubo_fields` and the textures `channels`.
fn shadertoy_fragment(ubo_fields: &str, channels: &[String], fragment_code: &str) -> String {
    let ubo_declaration = if ubo_fields.is_empty() {
        String::new()
    } else {
        format!(
            r"
layout (set = {BIND_GROUP_INDEX}, binding = 0) uniform {UBO_NAME} {{
    {ubo_fields}
}};"
        )
    };
    // Each channel's texture and sampler, after the uniform block's binding.
    let channel_declarations: String = (channels.iter().zip(0u32..))
        .map(|(channel, index)| {
            texture_2d_declarations(channel, BIND_GROUP_INDEX, 1 + 2 * index, 2 + 2 * index)
        })
        .collect();

    // HACK(Shadertoy) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that Shadertoy shaders expect
    format!(
        "\
out vec4 _coollab_OutColor;
#define gl_FragCoord vec4(gl_FragCoord.x, iResolution.y - gl_FragCoord.y, gl_FragCoord.zw) // TODO(Shadertoy) TODO(ISF) Do we really need this hack ? Can't we just flip the image afterwards or something?
{ubo_declaration}
{channel_declarations}
{fragment_code}
void main()
{{
  mainImage(_coollab_OutColor, gl_FragCoord.xy);
  _coollab_OutColor.a = 1.;
}}
"
    )
}

impl TypedDataNode for DtnShadertoy {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    /// Appends a call of the shader, compiled with the graph: its GLSL
    /// compiles on a slice of the task building it, not here.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let shader_code: Arc<str> = self.shader_code.into();
        let callee = Callee::new("the Shadertoy shader", None, move |task| {
            let shader_code = shader_code.clone();
            Box::pin(async move {
                let graph: Box<dyn ErasedDataNode> =
                    Box::new(build_graph(&shader_code, task).await?);
                Ok((graph, Vec::new()))
            })
        });
        let mut call = DtnCall::new(
            self.label,
            &self.interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )?;
        // Its own pins, passed on to the call's of the same name.
        for input in &self.inputs {
            if let Some(producer) = input.producer() {
                call.input_pin(&input.name)?.connect(producer)?;
            }
        }
        graph.add_node(call).output_pin()?.try_typed()
    }
}

/// The graph of `shader_code`, which the compiler compiles as a unit of its
/// own: the fullscreen pass rendering it, its GLSL compiled on a slice of
/// `task`, to reflect what it binds.
async fn build_graph(shader_code: &str, task: &TaskContext) -> Result<DataGraph> {
    let scene_name = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy's pass is labelled alike; give DtnShadertoy a name
    let mut graph = DataGraph::new();
    // Parse once and apply the foreign-GLSL fixes.
    let mut fragment_unit =
        parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
    let variables_read = unshadowed_variables_read(&fragment_unit);
    let channels = channels_read(&variables_read);
    // Its parameters: one per channel it reads, then one per role.
    let (channel_images, roles) = graph.declare_parameters(
        &interface_of(&variables_read)?.inputs,
        &BoundTypes::default(),
    )?;
    let render_size = roles.required::<DtyImageSize>(&InheritedRole::render_size())?;
    // A Shadertoy declares no channel: strict GLSL scoping, a local of a
    // channel's name keeping its own meaning.
    alias_images_as_samplers(
        &mut fragment_unit,
        &channels,
        InitializerScope::IncludesDeclaredNames,
    );
    let (fragment_shader, uniform_block) = {
        let fragment_code = ast::emit(&fragment_unit);
        let mut uniform_block = GlslUniformBlock::new();
        add_builtin_shadertoy_uniforms(&variables_read, &roles, &mut uniform_block, &mut graph)?;
        (
            shadertoy_fragment(&uniform_block.declarations, &channels, &fragment_code),
            uniform_block,
        )
    };

    // TODO(Shadertoy) avoid the WGSL roundtrip once our naga fork matches wgpu's naga
    // version: hand the runtime the GLSL, for its `create_shader_module` to lower
    // and check, which keeps a source wgpu can show in errors and graphics debuggers
    // (a `ShaderSource::Naga` module has none).
    let fragment_wgsl = task
        .cpu(move || {
            let fragment_module = glsl_to_naga_module(
                &fragment_shader,
                naga::ShaderStage::Fragment,
                Default::default(),
            )?;
            naga_module_to_wgsl(&fragment_module)
        })
        .await??;
    // TODO(Shadertoy) debug option to print the graph and surface the output

    // It renders in what its channels hold, so a 16-bit or an overshooting
    // image keeps its precision or its overshoot.
    let target = if channel_images.is_empty() {
        ColorTarget::Format(GENERATOR_FORMAT)
    } else {
        ColorTarget::join_of(&mut graph, &channel_images)?
    };
    // A Shadertoy reads the raw values of its channels, as WebGL uploads them.
    // The composite reflects the same UBO block out of the fragment WGSL and
    // builds it, so each `uniform_block` producer connects to its field by name.
    let mut pass = DtnFullscreenPass::new(
        &fragment_wgsl,
        target.clone(),
        TextureReads::All(foreign_image_accepts()),
    )?;
    pass.label = Some(format!("'{scene_name}'"));
    let color_attachment = {
        let mut attachment = target.initial_color_attachment()?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)
    };
    pass.color_attachment.connect(color_attachment);
    pass.connect_uniform_block(uniform_block)?;
    if !channels.is_empty() {
        // TODO(Shadertoy) a channel's filter and wrap, which Shadertoy sets
        // per channel (mipmapped and repeating by default)
        let sampler = graph.add_node(DtnConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes::default(),
        ));
        for (channel, image) in channels.iter().zip(channel_images) {
            pass.input_pin(&texture_binding_name(channel))?
                .connect(image)?;
            pass.input_pin(&sampler_binding_name(channel))?
                .connect(sampler)?;
        }
    }
    let image = graph.add_node(pass);
    graph.set_output(image);
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface_of_code(code: &str) -> Interface {
        interface_of(&variables_read(code).unwrap()).unwrap()
    }

    fn output_produces(interface: &Interface) -> &Produces {
        &interface.outputs[0].contract.simple().unwrap().produces
    }

    /// Only the channels the code reads are inputs, and the image it renders
    /// is in their join.
    #[test]
    fn a_shader_reading_channels_renders_in_their_join() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { color = texture(iChannel1, coord) + texture(iChannel3, coord); }",
        );
        let ids = vec![
            SlotId::new("channel_1").unwrap(),
            SlotId::new("channel_3").unwrap(),
        ];
        let inputs: Vec<&SlotId> = (interface.inputs.iter())
            .map(|slot| &slot.contract.id)
            .filter(|id| id.as_str().starts_with("channel"))
            .collect();
        assert_eq!(inputs, ids.iter().collect::<Vec<_>>());
        assert_eq!(output_produces(&interface), &Produces::Join(ids));
    }

    #[test]
    fn a_shader_reading_no_channel_renders_in_8_bits() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { color = vec4(1.); }",
        );
        assert!(matches!(output_produces(&interface), Produces::Fixed(_)));
    }

    /// A local named like a channel is not the channel.
    #[test]
    fn a_local_shadowing_a_channel_is_no_input() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { vec4 iChannel0 = vec4(1.); color = iChannel0; }",
        );
        assert!(matches!(output_produces(&interface), Produces::Fixed(_)));
    }
}
