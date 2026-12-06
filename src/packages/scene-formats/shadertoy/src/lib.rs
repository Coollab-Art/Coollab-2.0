//! A Shadertoy shader (`mainImage`) as a HirNode, [`HirShadertoy`], a call of
//! the shader compiled with the graph; not yet a `SceneFormat`.

use compiler::hir_graph::{ErasedHirNode, HirGraph, HirNode, TypedHirNode};
use compiler::ir::{HirCall, HirConstant, IrGraph, UpdateRate, argument_pin, callee_output_spec};
use compiler::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec, TypedAtConstruction};
use compiler::{BuiltinUniform, Callee, GlslUniformBlock, RoleProducers, builtin_roles_read};
use runtime::operations::prelude::{
    DtyColorImage, DtyImageSize, MipmapMode, SamplerAddressModes, SamplerFilter,
};
use slots::prelude::{IntegerValue, Vector4Value};
use slots::{BoundTypes, Encoding, Format, Held, LeafType, ProducedEncoding};
use slots::{InheritedRole, InputSlot, Interface, SlotId};
use std::collections::HashSet;
use std::sync::Arc;
use tasks::TaskContext;
use utils::{OptionExt, Result, session_hash};

use compiler::gpu_helpers::{
    FULLSCREEN_VERTEX_COUNT, HirConstantSampler, HirForeignPass, NO_ANISOTROPY,
    fullscreen_vertex_wgsl,
};
use compiler::ir::ColorTarget;
use shader_utils::{
    FOREIGN_GENERATOR_TARGET, ForeignGlslFixes, ImageReads, InitializerScope, ReadLevels,
    VaryingRewrite, alias_images_as_samplers, apply_foreign_glsl_fixes, ast,
    foreign_color_convention, foreign_function_input, foreign_image_accepts, foreign_image_input,
    foreign_output_produces, glsl_to_naga_module, image_read_stubs_glsl, rewrite_image_reads,
    sampler_binding_name, texture_2d_declarations, texture_binding_name, unshadowed_variables_read,
};

/// The uniform block the Shadertoy codegen declares. Emitted into the GLSL, then
/// reflected back out of the compiled fragment by `HirFullscreenPass`,
/// which turns each field into a pin the uniform producers connect to by name.
const UBO_NAME: &str = "_coollab_UniformBufferObject";
const BIND_GROUP_INDEX: u32 = 0;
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
/// a HirNode: its pins are the channels it reads (`channel_0` for
/// `iChannel0`...), each a function of a position composed where the code
/// reads it, or a texture where the code uses it otherwise, then the roles it
/// reads (the render size, the date for `iDate`, the clock for
/// `iTime`/`iFrame`/...), which its graph forwards; one image output.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirShadertoy {
    label: String,
    /// What it calls: its graph, compiled with the graph placing it. Made once, shared by every
    /// clone: a function wired into a channel crosses the call, whose callee is built before the
    /// graph placing it expands.
    #[hir_node(callees)]
    callee: Callee,
    /// What it takes and gives, read from what its code reads.
    interface: Interface,
    /// One per input of its interface, in order.
    inputs: Vec<InputPin<TypedAtConstruction>>,
    output: OutputPinSpec,
}

impl HirShadertoy {
    /// Errs when `shader_code` does not parse: its pins depend on what it
    /// reads.
    pub fn new(shader_code: impl Into<String>) -> Result<Self> {
        let shader_code: String = shader_code.into();
        let interface = interface_of(&ParsedShadertoy::parse(&shader_code)?)?;
        let inputs = (interface.inputs.iter())
            .map(|slot| argument_pin(slot, &BoundTypes::default()))
            .collect::<Result<_>>()?;
        let output = callee_output_spec(
            &interface,
            (interface.outputs.first()).internal_context("a Shadertoy outputs its image")?,
            &BoundTypes::default(),
        )?;
        let shader_code: Arc<str> = shader_code.into();
        // Keyed by its code, which is all its graph depends on: every Shadertoy of that code shares
        // one build and one compile.
        let key = format!("shadertoy/{:x}", session_hash(&shader_code));
        let callee = Callee::new("the Shadertoy shader", Some(key), move |task| {
            let shader_code = shader_code.clone();
            Box::pin(async move {
                let graph: Box<dyn ErasedHirNode> =
                    Box::new(build_graph(&shader_code, task).await?);
                Ok((graph, Vec::new()))
            })
        });
        Ok(Self {
            label: "Shadertoy".to_owned(),
            callee,
            interface,
            inputs,
            output,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![self.output.clone()]
    }
}

/// A Shadertoy's code, parsed and adapted once, and what it reads.
struct ParsedShadertoy {
    fragment: ast::TranslationUnit,
    /// The variables it reads that it does not declare: the builtins (`iTime`, `iDate`...)
    /// its host provides.
    variables_read: HashSet<String>,
    /// The channels it reads, in order.
    channels: Vec<Channel>,
}

/// A channel a Shadertoy reads.
struct Channel {
    /// Its index among [`CHANNELS`].
    index: usize,
    /// Its Shadertoy name, `iChannel0`...
    name: &'static str,
    /// The levels its reads pick, when they are all rewritten into calls of its read functions
    /// (`shader_utils::rewrite_image_reads`): it takes a function of a position. `None` for a
    /// channel bound as a texture, one of its uses being none the read functions express.
    function_read: Option<ReadLevels>,
}

impl ParsedShadertoy {
    fn parse(raw_code: &str) -> Result<Self> {
        let mut fragment = ast::parse(raw_code)?;
        let read_as_written = unshadowed_variables_read(&fragment);
        let channel_names: Vec<String> = (CHANNELS.iter())
            .filter(|channel| read_as_written.contains(**channel))
            .map(|channel| (*channel).to_owned())
            .collect();
        // Before the Y-flip: a read rewritten keeps the coordinates the shader wrote. A Shadertoy
        // declares no channel: strict GLSL scoping, a local of a channel's name keeping its own
        // meaning.
        let reads = rewrite_image_reads(
            &mut fragment,
            &channel_names,
            InitializerScope::IncludesDeclaredNames,
        )?;
        apply_foreign_glsl_fixes(
            &mut fragment,
            naga::ShaderStage::Fragment,
            ForeignGlslFixes {
                opengl_to_vulkan: true,
                rewrite_varyings: VaryingRewrite::Skip,
                strip_unknown_uniforms: true,
                flip_y: true,
            },
        )?;
        let channels = (CHANNELS.into_iter().enumerate())
            .filter_map(|(index, name)| {
                let (_, reads) = reads.iter().find(|(read, _)| read == name)?;
                Some(Channel {
                    index,
                    name,
                    function_read: match reads {
                        ImageReads::Rewritten { levels } => Some(*levels),
                        ImageReads::KeptAsTexture { .. } => None,
                    },
                })
            })
            .collect();
        Ok(Self {
            variables_read: unshadowed_variables_read(&fragment),
            fragment,
            channels,
        })
    }

    /// Whether some channel is read through its read functions.
    fn reads_functions(&self) -> bool {
        (self.channels.iter()).any(|channel| channel.function_read.is_some())
    }
}

/// The id of the slot the channel of `index` (`iChannel0`'s 0) is passed through.
fn channel_slot_id(index: usize) -> Result<SlotId> {
    SlotId::new(format!("channel_{index}"))
}

/// The inherited roles the shader reads: it always renders at the render
/// size, and its builtins read theirs (the date through `iDate`).
fn roles_read(variables_read: &HashSet<String>) -> Vec<InheritedRole> {
    let mut roles = vec![InheritedRole::render_size()];
    roles.extend(builtin_roles_read(variables_read, SHADERTOY_BUILTINS));
    roles
}

/// What `shadertoy` renders into, by what it reads: as an ISF does, a function wired into a
/// channel has no storage to join and may overshoot, so a shader reading one renders in 16-bit
/// floats; else the join of the channels bound as textures, or 8 bits for a generator.
fn produces(shadertoy: &ParsedShadertoy) -> Result<ProducedEncoding> {
    if shadertoy.reads_functions() {
        return Ok(ProducedEncoding::Fixed(Held::Stored(
            foreign_color_convention(Format::F16)?,
        )));
    }
    let textures = (shadertoy.channels.iter())
        .map(|channel| channel_slot_id(channel.index))
        .collect::<Result<Vec<_>>>()?;
    Ok(foreign_output_produces(textures))
}

/// The interface of `shadertoy`: one input per channel it reads, then one per role, the image
/// it renders out.
fn interface_of(shadertoy: &ParsedShadertoy) -> Result<Interface> {
    // Shadertoy shaders output `Color`s, as an ISF does.
    let mut interface = Interface::image_generator(LeafType::COLOR_IMAGE, produces(shadertoy)?)?;
    for channel in &shadertoy.channels {
        let id = channel_slot_id(channel.index)?;
        // A `Color` in sRGB with straight alpha, at any width (Shadertoy shaders were written
        // for display-referred values): `Radiance` wired in is shown as a `Color` first,
        // tonemapped by default.
        let contract = match channel.function_read {
            Some(_) => foreign_function_input(id)?,
            None => foreign_image_input(id),
        };
        let label = Some(channel.name.to_owned());
        interface
            .inputs
            .push(InputSlot::new(contract).with_label(label, None));
    }
    for role in roles_read(&shadertoy.variables_read) {
        interface.inputs.push(InputSlot::of_inherited_role(role));
    }
    interface.signature().verify()?;
    Ok(interface)
}

fn add_builtin_shadertoy_uniforms(
    variables_read: &HashSet<String>,
    roles: &RoleProducers,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut HirGraph,
) -> Result<()> {
    // TODO(Shadertoy) support all these inputs:
    // uniform float     iChannelTime[4];       // channel playback time (in seconds)
    // uniform vec3      iChannelResolution[4]; // channel resolution (in pixels)
    // uniform vec4      iMouse;                // mouse pixel coords. xy: current (if MLB down), zw: click
    // uniform samplerCube iChannel0..3;        // a cube map input channel
    // uniform float     iSampleRate;           // sound sample rate (i.e., 44100)

    uniform_block.add_builtins(variables_read, SHADERTOY_BUILTINS, roles)?;

    if variables_read.contains("iMouse") {
        let producer = graph.add_node(HirConstant::new(Vector4Value::new(0., 0., 0., 0.)));
        uniform_block.add_field(Encoding::Vector4, "iMouse", producer, None)?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // Its `vec2` stores the `ImageSize`, which the compiler converts.
        uniform_block.add_field(
            Encoding::Vector2, // TODO(Shadertoy) should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            roles.required::<DtyImageSize>(&InheritedRole::render_size())?,
            None,
        )?;
    }
    Ok(())
}

/// The fragment shader running `fragment_code`'s `mainImage`, reading the
/// uniform block declaring `ubo_fields` and the textures `channels`.
/// The fragment shader running `fragment_code`'s `mainImage`, reading the uniform block
/// declaring `ubo_fields`, the textures `textures` and the read functions of the channels
/// `functions`.
fn shadertoy_fragment(
    ubo_fields: &str,
    textures: &[&str],
    functions: &[&str],
    fragment_code: &str,
) -> String {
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
    // Each texture and its sampler, after the uniform block's binding.
    let texture_declarations: String = (textures.iter().zip(0u32..))
        .map(|(channel, index)| {
            texture_2d_declarations(channel, BIND_GROUP_INDEX, 1 + 2 * index, 2 + 2 * index)
        })
        .collect();
    let read_function_stubs: String = (functions.iter())
        .map(|channel| image_read_stubs_glsl(channel))
        .collect();

    // HACK(Shadertoy) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that Shadertoy shaders expect
    format!(
        "\
out vec4 _coollab_OutColor;
#define gl_FragCoord vec4(gl_FragCoord.x, iResolution.y - gl_FragCoord.y, gl_FragCoord.zw) // TODO(Shadertoy) TODO(ISF) Do we really need this hack ? Can't we just flip the image afterwards or something?
{ubo_declaration}
{texture_declarations}
{read_function_stubs}
{fragment_code}
void main()
{{
  mainImage(_coollab_OutColor, gl_FragCoord.xy);
  _coollab_OutColor.a = 1.;
}}
"
    )
}

impl TypedHirNode for HirShadertoy {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    /// Appends a call of the shader, compiled with the graph: its GLSL
    /// compiles on a slice of the task building it, not here.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let mut call = HirCall::new(
            self.label,
            &self.interface,
            &BoundTypes::default(),
            self.callee,
            UpdateRate::EveryFrame,
        )?;
        // Its own pins, passed on to the call's of the same name.
        for input in &self.inputs {
            if let Some(producer) = input.producer() {
                call.input_pin(&input.name)?.connect(producer)?;
            }
        }
        graph.add_node(call)?.output_pin()?.try_typed()
    }
}

/// The graph of `shader_code`, which the compiler compiles as a unit of its
/// own: the pass rendering it, its GLSL compiled on a slice of `task`, to
/// reflect what it binds. A channel read through its read functions composes
/// what is wired into it where the code reads it.
async fn build_graph(shader_code: &str, task: &TaskContext) -> Result<HirGraph> {
    let scene_name = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy's pass is labelled alike; give HirShadertoy a name
    let mut graph = HirGraph::new();
    let shadertoy = ParsedShadertoy::parse(shader_code)?;
    let interface = interface_of(&shadertoy)?;
    let reads_functions = shadertoy.reads_functions();
    let ParsedShadertoy {
        fragment: mut fragment_unit,
        variables_read,
        channels,
    } = shadertoy;
    // Its parameters: one per channel it reads, then one per role.
    let (channel_producers, roles) =
        graph.declare_parameters(&interface.inputs, &BoundTypes::default())?;
    let render_size = roles.required::<DtyImageSize>(&InheritedRole::render_size())?;
    let mut textures = Vec::new();
    let mut functions = Vec::new();
    for (channel, producer) in channels.iter().zip(channel_producers) {
        match channel.function_read {
            Some(levels) => functions.push((channel.name, levels, producer)),
            None => textures.push((channel.name, producer)),
        }
    }
    let texture_names: Vec<&str> = textures.iter().map(|(name, _)| *name).collect();
    let function_names: Vec<&str> = functions.iter().map(|(name, _, _)| *name).collect();
    alias_images_as_samplers(
        &mut fragment_unit,
        &(texture_names.iter())
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>(),
        InitializerScope::IncludesDeclaredNames,
    );
    let (fragment_shader, uniform_block) = {
        let fragment_code = ast::emit(&fragment_unit);
        let mut uniform_block = GlslUniformBlock::new();
        add_builtin_shadertoy_uniforms(&variables_read, &roles, &mut uniform_block, &mut graph)?;
        (
            shadertoy_fragment(
                &uniform_block.declarations,
                &texture_names,
                &function_names,
                &fragment_code,
            ),
            uniform_block,
        )
    };

    let fragment_module = task
        .cpu(move || {
            glsl_to_naga_module(
                &fragment_shader,
                naga::ShaderStage::Fragment,
                Default::default(),
            )
        })
        .await??;
    // TODO(Shadertoy) debug option to print the graph and surface the output

    // It renders in what its textures hold, so a 16-bit or an overshooting image keeps its
    // precision or its overshoot (`produces`).
    let target = if reads_functions {
        foreign_color_convention(Format::F16)?.into()
    } else {
        ColorTarget::join_of_or(
            &mut graph,
            &(textures.iter())
                .map(|(_, producer)| producer.clone())
                .collect::<Vec<_>>(),
            FOREIGN_GENERATOR_TARGET,
        )?
    };
    // A Shadertoy reads the raw values of its textures, as WebGL uploads them.
    let texture_reads = (texture_names.iter())
        .map(|name| (texture_binding_name(name), foreign_image_accepts()))
        .collect();
    let mut pass = HirForeignPass::new(
        fullscreen_vertex_wgsl(),
        fragment_module,
        texture_reads,
        target,
    )?;
    pass.label = Some(format!("'{scene_name}'"));
    pass.size.connect(render_size);
    pass.render_size.connect(render_size);
    pass.vertex_end
        .connect(graph.add_node(HirConstant::new(IntegerValue(
            FULLSCREEN_VERTEX_COUNT.into(),
        ))));
    pass.connect_uniform_block(uniform_block)?;
    if !textures.is_empty() {
        // TODO(Shadertoy) a channel's filter and wrap, which Shadertoy sets
        // per channel (mipmapped and repeating by default)
        let sampler = graph.add_node(HirConstantSampler::new(
            SamplerFilter::Linear,
            MipmapMode::Off,
            NO_ANISOTROPY,
            SamplerAddressModes::default(),
        ));
        for (channel, image) in textures {
            pass.input_pin(&texture_binding_name(channel))?
                .connect(image)?;
            pass.input_pin(&sampler_binding_name(channel))?
                .connect(sampler)?;
        }
    }
    // Read at the levels its reads pick, as Shadertoy mipmaps a channel by default.
    for (channel, levels, function) in functions {
        pass.add_read(channel, levels);
        pass.input_pin(channel)?.connect(function)?;
    }
    let image = graph.add_node(pass);
    graph.set_output(image);
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface_of_code(code: &str) -> Interface {
        interface_of(&ParsedShadertoy::parse(code).unwrap()).unwrap()
    }

    fn output_produces(interface: &Interface) -> &ProducedEncoding {
        &interface.outputs[0].contract.leaf().unwrap().encoding
    }

    /// The ids of the channels `interface` takes.
    fn channel_inputs(interface: &Interface) -> Vec<&SlotId> {
        (interface.inputs.iter())
            .map(|slot| &slot.contract.id)
            .filter(|id| id.as_str().starts_with("channel"))
            .collect()
    }

    fn channels(indices: &[usize]) -> Vec<SlotId> {
        (indices.iter())
            .map(|index| channel_slot_id(*index).unwrap())
            .collect()
    }

    /// Only the channels the code reads are inputs, each taking a function, and the image it
    /// renders is in 16-bit floats: what is wired there has no storage to join, and may
    /// overshoot.
    #[test]
    fn a_shader_reading_channels_takes_functions_and_renders_in_floats() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { color = texture(iChannel1, coord) + texture(iChannel3, coord); }",
        );
        let ids = channels(&[1, 3]);
        assert_eq!(channel_inputs(&interface), ids.iter().collect::<Vec<_>>());
        for input in &interface.inputs[..2] {
            assert_eq!(input.contract.leaf().unwrap().carrier, slots::Carrier::Code);
        }
        let ProducedEncoding::Fixed(held) = output_produces(&interface) else {
            panic!("a shader reading functions renders in a fixed format");
        };
        assert_eq!(held.format(), Some(Format::F16));
    }

    /// A channel passed to a function of the shader is bound as a texture, and the image it
    /// renders is in the join of its textures.
    #[test]
    fn a_shader_reading_channels_as_textures_renders_in_their_join() {
        let interface = interface_of_code(
            "vec4 read(sampler2D image, vec2 coord) { return texture(image, coord); }
void mainImage(out vec4 color, in vec2 coord) { color = read(iChannel1, coord) + read(iChannel3, coord); }",
        );
        let ids = channels(&[1, 3]);
        assert_eq!(channel_inputs(&interface), ids.iter().collect::<Vec<_>>());
        assert_eq!(output_produces(&interface), &ProducedEncoding::Join(ids));
    }

    #[test]
    fn a_shader_reading_no_channel_renders_in_8_bits() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { color = vec4(1.); }",
        );
        assert!(matches!(
            output_produces(&interface),
            ProducedEncoding::Fixed(_)
        ));
    }

    /// A local named like a channel is not the channel.
    #[test]
    fn a_local_shadowing_a_channel_is_no_input() {
        let interface = interface_of_code(
            "void mainImage(out vec4 color, in vec2 coord) { vec4 iChannel0 = vec4(1.); color = iChannel0; }",
        );
        assert!(matches!(
            output_produces(&interface),
            ProducedEncoding::Fixed(_)
        ));
    }
}
