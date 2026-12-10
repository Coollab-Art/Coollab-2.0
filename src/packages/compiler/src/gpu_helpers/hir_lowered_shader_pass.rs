//! A pass of a shader lowered by naga that no function can be - an ISF with a vertex shader of
//! its own - which reads each image input it can as a function reading a texture does: what is
//! wired into the input is composed where the code calls the input's read functions
//! (`texture_reading.rs`), in the one shader the code is the entry of, so a shape wired into it is
//! read as code, never baked, at any resolution the code asks for - but where the code also reads
//! it as a texture of its own (`TextureAccess::ReadFunctionsAndTexture`), baked at the resolution
//! the code reads it over, as a function reading it bakes it.

use super::function_shader::{
    BakeReader, FunctionShader, ImageFilter, ImageReading, LeafNames, ReaderPoints, UNIFORM_STRUCT,
    UNIFORM_VARIABLE, prelude_wgsl_of,
};
use super::texture_reading::{
    CapturedTexture, ReadAdapters, SampledRegion, add_read_bindings, texture_read_size,
};
use super::{HirInitialColorAttachment, HirMeshPass, TextureReads, UniformFields};
use crate::glsl_uniform_block::GlslUniformBlock;
use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::{ShaderInterface, entry_calls_per_evaluation};
use crate::wgsl_composer::{CodeEnvironment, ComposedShader, WgslComposer};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use shader_utils::{ImageReadFunction, naga_module_to_wgsl};
use slots::{AcceptedEncodings, Encoding, Role, ValueType};
use utils::{OptionExt, Result, ResultExt};

/// A [`TextureRead`] of the pass, and its pin, named after the image.
#[derive(Debug, Clone)]
struct PassRead {
    read: TextureRead,
    function: InputPin<TypedAtConstruction>,
}

/// A uniform field of the fragment shader, as its caller declared it.
#[derive(Debug, Clone)]
struct DeclaredField {
    name: String,
    taken_value_type: ValueType,
    encoding: Encoding,
    role: Option<Role>,
}

/// One render pass of a lowered fragment shader into an image of `size`, through the vertex stage
/// given, which reads none of the images read as functions. Its pins are the shader's own bindings
/// and uniform fields, reflected - but the texture and sampler of an image it reads as a texture
/// of its own, bound to the image's -, then one per image it reads as a function, named after the
/// image, read over its resolution (`texture_read_size`). Code read with no
/// resolution of its own reads the unit's render size, which the unit then takes
/// (`IrGraph::render_size`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirLoweredShaderPass {
    pub label: Option<String>,
    /// The size of the image it renders, in pixels.
    pub size: InputPin<DtyImageSize>,
    pub vertex_end: InputPin<DtyCount>,
    vertex_wgsl: String,
    fragment: naga::Module,
    /// The first bind group neither stage binds, which the functions it reads are bound in.
    free_group: u32,
    /// What each texture of the fragment shader's own reads.
    texture_reads: TextureReads,
    interface: ShaderInterface,
    inputs: Vec<InputPin<TypedAtConstruction>>,
    declared_fields: Vec<DeclaredField>,
    #[hir_node(pin_in = "function")]
    reads: Vec<PassRead>,
    #[hir_node(pin_group)]
    target: ColorTarget,
}

/// A read's function, resolved in the graph, how the shader names its leaves, and the resolution
/// it is read over.
struct ResolvedRead {
    function: FunctionShader,
    leaf_names: LeafNames,
    size: OutputPin<DtyImageSize>,
}

impl HirLoweredShaderPass {
    /// `fragment` is a shader lowered by naga, declaring the read functions of the images it reads
    /// as functions as stubs, which reads each image of `reads` through them from what is given
    /// with it, a function of a position or an image; it renders into `target`. `texture_reads`
    /// says what its own textures accept, none of those `reads` binds. Errs where the shaders'
    /// interface cannot be reflected.
    pub fn new(
        vertex_wgsl: &str,
        fragment: naga::Module,
        texture_reads: TextureReads,
        reads: Vec<(TextureRead, OutputPin<TypedAtConstruction>)>,
        target: ColorTarget,
    ) -> Result<Self> {
        let vertex = crate::parse_wgsl::parse_wgsl_we_wrote(vertex_wgsl, "the vertex shader")?;
        // Reflected as the WGSL its expansion writes, which names what the lowered code leaves
        // unnamed (a uniform block with no instance name) as the vertex stage's WGSL does: the
        // pins are those of the pass it expands into.
        let fragment_as_written = crate::parse_wgsl::parse_wgsl_we_wrote(
            &naga_module_to_wgsl(&fragment)
                .internal_context("writing a lowered fragment shader")?,
            "the fragment shader",
        )?;
        // The texture and sampler of an image it reads as a texture of its own are bound to the
        // image's when it expands: reflected, but no pins of the pass.
        let bound_by_reads: Vec<&str> = (reads.iter())
            .flat_map(|(read, _)| match &read.access {
                TextureAccess::ReadFunctions => Vec::new(),
                TextureAccess::ReadFunctionsAndTexture { texture, sampler } => {
                    vec![texture.as_str(), sampler.as_str()]
                }
            })
            .collect();
        let reflected_texture_reads = texture_reads.clone().joined(TextureReads::ByName(
            (reads.iter())
                .filter_map(|(read, _)| match &read.access {
                    TextureAccess::ReadFunctions => None,
                    TextureAccess::ReadFunctionsAndTexture { texture, .. } => Some((
                        texture.clone(),
                        AcceptedEncodings::only(read.convention.encoding),
                    )),
                })
                .collect(),
        ))?;
        let (interface, mut inputs) = ShaderInterface::reflect(
            &[
                (&vertex, wgpu::ShaderStages::VERTEX),
                (&fragment_as_written, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
            reflected_texture_reads,
            &[],
        )?;
        inputs.retain(|input| !bound_by_reads.contains(&input.name.as_str()));
        let reads = (reads.into_iter())
            .map(|(read, producer)| {
                let mut function =
                    InputPin::new_typed(read.image.clone(), read.function_type().pin_type());
                function.connect(producer)?;
                Ok(PassRead { read, function })
            })
            .collect::<Result<_>>()?;
        let free_group = [&vertex, &fragment]
            .iter()
            .flat_map(|module| module.global_variables.iter())
            .filter_map(|(_, global)| global.binding.as_ref().map(|binding| binding.group + 1))
            .max()
            .unwrap_or(0);
        Ok(hir_lowered_shader_pass_with_pins!({
            label: None,
            vertex_wgsl: vertex_wgsl.to_owned(),
            fragment,
            free_group,
            texture_reads,
            interface,
            inputs,
            declared_fields: Vec::new(),
            reads,
            target,
        }))
    }

    /// Declares each field of `block`, the uniform block of the fragment shader's own fields - the
    /// ValueType it takes and the encoding it stores - then connects its pin to the field's
    /// producer.
    pub fn connect_uniform_block(&mut self, block: GlslUniformBlock) -> Result<()> {
        for field in block.fields {
            self.declare_uniform_field_taking(
                &field.name,
                field.taken_value_type,
                field.encoding,
                field.role,
            )?;
            self.input_pin(&field.name)?.connect(field.producer)?;
        }
        Ok(())
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("color", self.data_type())]
    }
}

impl DataOutputNode for HirLoweredShaderPass {
    fn data_type(&self) -> DataType {
        DataType::Slot(slots::SlotType::Leaf(self.target.image_type().clone()))
    }
}

impl UniformFields for HirLoweredShaderPass {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]) {
        (&mut self.interface, &mut self.inputs)
    }

    fn declare_uniform_field_taking(
        &mut self,
        name: &str,
        takes: ValueType,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        self.interface
            .declare_ubo_field(&mut self.inputs, name, takes, encoding, role.clone())?;
        self.declared_fields.push(DeclaredField {
            name: name.to_owned(),
            taken_value_type: takes,
            encoding,
            role,
        });
        Ok(())
    }
}

impl TypedHirNode for HirLoweredShaderPass {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let pass_size = self.size.require_producer()?;
        let reads = self.resolved_reads(graph)?;
        let fragment = self.composed_fragment(&reads)?;
        let target = self.target.clone();
        let mut pass = self.mesh_pass(graph, &reads, &fragment)?;
        let attachment = {
            let attachment =
                HirInitialColorAttachment::transparent(graph, target.clone(), pass_size);
            graph.add_node(attachment)?
        };
        let output = pass.sole_color_output("color")?;
        pass.add_color_target(output.clone(), target, None, attachment)?;
        graph.add_node(pass)?.output_pin_named(&output)
    }
}

impl HirLoweredShaderPass {
    /// Each read, its function resolved in `graph`, with the resolution it is read over
    /// (`texture_read_size`), its leaves named apart from the other reads'. Read baked at that
    /// resolution where `worth_baking` says so - a heavy function read at many taps - and the
    /// pass's pixels are that grid, so a bake is never read finer than its texels.
    fn resolved_reads(&self, graph: &mut IrGraph) -> Result<Vec<ResolvedRead>> {
        let pass_size = self.size.require_producer()?;
        let mut resolved = Vec::with_capacity(self.reads.len());
        for (index, PassRead { read, function }) in self.reads.iter().enumerate() {
            let size = texture_read_size(graph, function)?;
            let points = if size.address == pass_size.address {
                ReaderPoints::Grid(size)
            } else {
                ReaderPoints::Unknown
            };
            let reader = BakeReader {
                points,
                evaluations_per_point: self.evaluations_per_point(read),
                has_fragment_stage: true,
            };
            let function = match read.access {
                TextureAccess::ReadFunctions => FunctionShader::read_as(
                    graph,
                    function,
                    &read.function_type(),
                    ImageFilter::Hardware,
                    ImageReading::AsATexture,
                    &reader,
                )?,
                TextureAccess::ReadFunctionsAndTexture { .. } => {
                    FunctionShader::read_as_its_texture(
                        graph,
                        function,
                        &read.function_type(),
                        ImageFilter::Hardware,
                        read.filter,
                        &reader,
                    )?
                }
            };
            resolved.push(ResolvedRead {
                function,
                leaf_names: LeafNames {
                    uniform_variable: UNIFORM_VARIABLE,
                    prefix: format!("read{index}_"),
                },
                size,
            });
        }
        Ok(resolved)
    }

    /// How many times its fragment shader calls the read functions of `read` per pixel, loops
    /// counted (`entry_calls_per_evaluation`).
    fn evaluations_per_point(&self, read: &TextureRead) -> f64 {
        let module = &self.fragment;
        let stubs: Vec<_> = [ImageReadFunction::Read, ImageReadFunction::ReadAt]
            .iter()
            .map(|function| function.name(&read.image))
            .filter_map(|name| {
                (module.functions.iter())
                    .find(|(_, function)| function.name.as_deref() == Some(name.as_str()))
                    .map(|(handle, _)| handle)
            })
            .collect();
        (module.entry_points.iter())
            .map(|entry| entry_calls_per_evaluation(module, &entry.function, &stubs))
            .fold(0., f64::max)
    }

    /// The fragment shader composed with what it reads: each read's stubs implemented by
    /// the read functions of its function, whose leaves - and its size field ([`size_field`]) -
    /// the prelude binds in the free bind group, and the texture and sampler of an image it reads
    /// as a texture of its own bound to that image's.
    fn composed_fragment(&self, reads: &[ResolvedRead]) -> Result<ComposedShader> {
        let size_fields: Vec<String> = (0..reads.len()).map(size_field).collect();
        let consumer_fields: Vec<(&str, &str)> = (size_fields.iter())
            .map(|field| (field.as_str(), "vec2f"))
            .collect();
        let shaders: Vec<(&FunctionShader, &LeafNames)> = (reads.iter())
            .map(|read| (&read.function, &read.leaf_names))
            .collect();
        let prelude = prelude_wgsl_of(&shaders, &consumer_fields, &[], self.free_group)?;
        let mut composer = WgslComposer::new(&prelude)?;
        let mut implementations = Vec::new();
        for ((PassRead { read, .. }, resolved), field) in
            self.reads.iter().zip(reads).zip(&size_fields)
        {
            let adapters = ReadAdapters {
                root: resolved
                    .function
                    .add_to(&mut composer, &resolved.leaf_names)?,
                size: composer
                    .add_part(
                        &format!("fn size() -> vec2f {{ return {UNIFORM_VARIABLE}.{field}; }}"),
                        &[],
                        &CodeEnvironment::none(),
                    )?
                    .function("size")?,
                sampled_region: (resolved
                    .function
                    .sampled_texture_binding(&resolved.leaf_names))
                .map(|texture| {
                    SampledRegion::of(&texture, UNIFORM_VARIABLE, ImageFilter::Hardware)
                }),
            };
            implementations.extend(add_read_bindings(
                &mut composer,
                read,
                adapters,
                |composer| {
                    let texture = (resolved.function)
                        .sampled_texture_binding(&resolved.leaf_names)
                        .with_internal_context(|| {
                            format!(
                                "the image `{}`, read as a texture, is read as no ImageData",
                                read.image
                            )
                        })?;
                    CapturedTexture::of(composer, &texture, read.filter)
                },
            )?);
        }
        composer.finish_with_entry(&self.fragment, &implementations)
    }

    /// The mesh pass running the vertex stage and `fragment`, its own pins plugged as they are
    /// here, and each read's bindings as `fragment` names them, its resolution in its size field.
    fn mesh_pass(
        self,
        graph: &mut IrGraph,
        reads: &[ResolvedRead],
        fragment: &ComposedShader,
    ) -> Result<HirMeshPass> {
        let names = fragment.names();
        let mut texture_reads = self.texture_reads;
        for read in reads {
            texture_reads =
                texture_reads.joined(read.function.texture_reads(&read.leaf_names, names)?)?;
        }
        let mut pass = HirMeshPass::new(&self.vertex_wgsl, &fragment.wgsl, texture_reads)?;
        pass.label = self.label;
        // Composing drops what the composed shader reads none of - the size field of an image it
        // reads as a texture, whose size `textureSize` gives -: no pin of the pass.
        for field in self.declared_fields {
            if !pass.has_input_pin(&field.name) {
                continue;
            }
            pass.declare_uniform_field_taking(
                &field.name,
                field.taken_value_type,
                field.encoding,
                field.role,
            )?;
        }
        for input in &self.inputs {
            if let Some(producer) = input.producer()
                && pass.has_input_pin(&input.name)
            {
                pass.input_pin(&input.name)?.connect(producer)?;
            }
        }
        for (index, read) in reads.iter().enumerate() {
            // One stage, the fragment's, declares both its fields and its bindings.
            (read.function).plug_bindings(&mut pass, graph, &read.leaf_names, names, names)?;
            let field = names.member(UNIFORM_STRUCT, &size_field(index))?;
            pass.declare_uniform_field(field, Encoding::Vector2, None)?;
            pass.input_pin(field)?
                .connect(read.size.into_output_pin())?;
        }
        pass.set_vertex_end(self.vertex_end.require_producer()?);
        Ok(pass)
    }
}

/// The uniform field holding the resolution the read of `read_index` reads, in pixels.
fn size_field(read_index: usize) -> String {
    format!("read{read_index}_size")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::{FILTERED_DISK, SHARP_DISK, compile_blocking, disk, loaded_image};
    use runtime::operations::prelude::Operation;
    use slots::Stored;
    use slots::prelude::IntegerValue;

    const VERTEX: &str = r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index), 0.0, 0.0, 1.0);
}";

    /// A shader reading the image `img` through each of its read functions.
    fn reading_img() -> naga::Module {
        let glsl = format!(
            r"#version 450
layout(location = 0) out vec4 color;
{}
void main() {{
    vec2 size = vec2(_coollab_size_img());
    color = _coollab_read_img(gl_FragCoord.xy / size)
        + _coollab_read_at_img(vec2(0.5), vec2(0.25));
}}",
            shader_utils::image_read_stubs_glsl("img")
        );
        shader_utils::glsl_to_naga_module(
            &glsl,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .expect("test fixture should compile")
    }

    /// The read of `image`, filtered linearly, through its read functions only.
    fn read(image: &str) -> TextureRead {
        TextureRead::gl(image, SamplerFilter::Linear, TextureAccess::ReadFunctions)
    }

    /// The pass reading `wired` through `img`, codegened: its render passes and its mip chains.
    fn passes_and_mip_chains_reading(
        wired: impl FnOnce(&mut HirGraph) -> OutputPin<TypedAtConstruction>,
    ) -> (usize, usize) {
        let mut graph = HirGraph::new();
        let render_size = graph.render_size();
        let wired = wired(&mut graph);
        let mut pass = HirLoweredShaderPass::new(
            VERTEX,
            reading_img(),
            TextureReads::NONE,
            vec![(read("img"), wired)],
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let output = graph.add_node(pass);
        graph.set_output(output);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let operations = &executable.entry_function().code.operations;
        let count = |predicate: fn(&Operation) -> bool| {
            operations
                .iter()
                .filter(|operation| predicate(operation))
                .count()
        };
        (
            count(|operation| matches!(operation, Operation::RenderPass(_))),
            count(|operation| matches!(operation, Operation::Mipmapped(_))),
        )
    }

    /// Code is composed where the shader reads, never baked, and nothing it reads gets levels,
    /// even read at a footprint of its own: a texture is read at its base level.
    #[test]
    fn a_lowered_shader_pass_reads_what_is_wired_in_without_levels() {
        for wgsl in [SHARP_DISK, FILTERED_DISK] {
            assert_eq!(
                passes_and_mip_chains_reading(|graph| disk(graph, wgsl)),
                (1, 0)
            );
        }
        assert_eq!(passes_and_mip_chains_reading(loaded_image).1, 0);
    }

    /// Each read composes a shader of its own, uniforms of the same names included: linked into
    /// one pass, they stay apart.
    #[test]
    fn a_lowered_shader_pass_reads_two_functions() {
        let glsl = format!(
            r"#version 450
layout(location = 0) out vec4 color;
{}
{}
void main() {{
    vec2 uv = gl_FragCoord.xy / vec2(_coollab_size_a());
    color = _coollab_read_a(uv) + _coollab_read_b(uv / vec2(_coollab_size_b()));
}}",
            shader_utils::image_read_stubs_glsl("a"),
            shader_utils::image_read_stubs_glsl("b"),
        );
        let fragment = shader_utils::glsl_to_naga_module(
            &glsl,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .unwrap();
        let mut graph = HirGraph::new();
        let render_size = graph.render_size();
        let a = disk(&mut graph, SHARP_DISK);
        let b = loaded_image(&mut graph);
        let mut pass = HirLoweredShaderPass::new(
            VERTEX,
            fragment,
            TextureReads::NONE,
            vec![(read("a"), a), (read("b"), b)],
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let output = graph.add_node(pass);
        graph.set_output(output);
        compile_blocking(Box::new(graph)).unwrap();
    }
}
