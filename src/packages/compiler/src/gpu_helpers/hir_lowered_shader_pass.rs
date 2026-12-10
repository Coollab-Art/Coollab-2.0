//! A pass of a shader lowered by naga that no function can be - an ISF with a vertex shader of
//! its own - which reads each image input it can as a function reading a texture does: what is
//! wired into the input is composed where the code calls the input's read functions
//! (`texture_reading.rs`), in the one shader the code is the entry of, so a shape wired into it is
//! read as code, never baked, at any resolution the code asks for - but where the code also reads
//! it as a texture of its own (`TextureAccess::ReadFunctionsAndTexture`), baked at the resolution
//! the code reads it over, as a function reading it bakes it. Each single value input it reads
//! through a stub (`shader_utils::value_read_stub_glsl`) is composed into each stage calling it
//! the same way: data as a uniform field, code called there.

use super::function_shader::{
    BakeReader, FOOTPRINT_MODULE, FOOTPRINT_VARIABLE, FunctionShader, ImageFilter, ImageReading,
    LeafNames, ReaderPoints, UNIFORM_STRUCT, UNIFORM_VARIABLE, needs_the_fragment_stage_error,
    prelude_wgsl_of,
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
use crate::uniform_field::wgsl_type_of_code;
use crate::wgsl_composer::{BindingNames, CodeEnvironment, ComposedShader, PartItem, WgslComposer};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use shader_utils::{ImageReadFunction, naga_module_to_wgsl};
use slots::{AcceptedEncodings, Encoding, Form, Role, ValueType};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A [`TextureRead`] of the pass, and its pin, named after the image.
#[derive(Debug, Clone)]
struct PassRead {
    read: TextureRead,
    function: InputPin<TypedAtConstruction>,
}

/// A single value a shader lowered by naga reads through the function `function`, which it
/// declares as a stub (`shader_utils::value_read_stub_glsl`), read as `read`: a single value, or
/// a function of a 2D position, which the fragment stage reads at the pixel it shades - lifted.
#[derive(Debug, Clone)]
pub struct ValueRead {
    pub function: String,
    pub read: ValueFunctionType,
}

/// A [`ValueRead`] of the pass, and its pin, named after its function.
#[derive(Debug, Clone)]
struct PassValueRead {
    read: ValueRead,
    value: InputPin<TypedAtConstruction>,
}

/// A uniform field of the fragment shader, as its caller declared it.
#[derive(Debug, Clone)]
struct DeclaredField {
    name: String,
    taken_value_type: ValueType,
    encoding: Encoding,
    role: Option<Role>,
}

/// One render pass of a lowered fragment shader into an image of `size`, through the lowered
/// vertex stage given, which reads none of the images read as functions. Its pins are the
/// shaders' own bindings and uniform fields, reflected - but the texture and sampler of an image
/// it reads as a texture of its own, bound to the image's -, then one per image it reads as a
/// function, named after the image, read over its resolution (`texture_read_size`), then one per
/// single value it reads through a stub, named after the stub. Code read with no resolution of its
/// own reads the unit's render size, which the unit then takes (`IrGraph::render_size`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirLoweredShaderPass {
    pub label: Option<String>,
    /// The size of the image it renders, in pixels.
    pub size: InputPin<DtyImageSize>,
    pub vertex_end: InputPin<DtyCount>,
    vertex: naga::Module,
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
    #[hir_node(pin_in = "value")]
    value_reads: Vec<PassValueRead>,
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

/// A single value read's function, resolved in the graph, and how the shaders name its leaves.
struct ResolvedValueRead {
    function: FunctionShader,
    leaf_names: LeafNames,
}

impl HirLoweredShaderPass {
    /// `vertex` and `fragment` are the stages of a shader lowered by naga. `fragment` declares the
    /// read functions of the images it reads as functions as stubs, which reads each image of
    /// `reads` through them from what is given with it, a function of a position or an image; it
    /// renders into `target`. Each stage declares as a stub the function of each of `value_reads`
    /// it reads, from what is given with it: only the fragment stage reads one at a pixel.
    /// `texture_reads` says what their own textures accept, none of those `reads` binds. Errs
    /// where the shaders' interface cannot be reflected.
    pub fn new(
        vertex: naga::Module,
        fragment: naga::Module,
        texture_reads: TextureReads,
        reads: Vec<(TextureRead, OutputPin<TypedAtConstruction>)>,
        value_reads: Vec<(ValueRead, OutputPin<TypedAtConstruction>)>,
        target: ColorTarget,
    ) -> Result<Self> {
        // Reflected as the WGSL their expansion writes, which names what the lowered code leaves
        // unnamed (a uniform block with no instance name): the pins are those of the pass it
        // expands into.
        let as_written = |module: &naga::Module, stage: &str| {
            crate::parse_wgsl::parse_wgsl_we_wrote(
                &naga_module_to_wgsl(module)
                    .with_internal_context(|| format!("writing a lowered {stage}"))?,
                stage,
            )
        };
        let vertex_as_written = as_written(&vertex, "vertex shader")?;
        let fragment_as_written = as_written(&fragment, "fragment shader")?;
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
                (&vertex_as_written, wgpu::ShaderStages::VERTEX),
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
        let value_reads = (value_reads.into_iter())
            .map(|(read, producer)| {
                if !read.read.form.is_function_of_a_position_2d() && read.read.form != Form::Value {
                    return Err(internal_error!(
                        "a lowered shader reads '{}' as a {:?}, which no stage calls",
                        read.function,
                        read.read.form
                    ));
                }
                if read.read.form != Form::Value && declares_function(&vertex, &read.function) {
                    return Err(internal_error!(
                        "the vertex stage reads '{}', a function of a position, at no pixel",
                        read.function
                    ));
                }
                let mut value = InputPin::new_typed(read.function.clone(), read.read.pin_type());
                value.connect(producer)?;
                Ok(PassValueRead { read, value })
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
            vertex,
            fragment,
            free_group,
            texture_reads,
            interface,
            inputs,
            declared_fields: Vec::new(),
            reads,
            value_reads,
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
        let values = self.resolved_value_reads(graph)?;
        let stages = self.composed_stages(&reads, &values)?;
        let target = self.target.clone();
        let mut pass = self.mesh_pass(graph, &reads, &values, &stages)?;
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

    /// Each single value read, its function resolved in `graph`, its leaves named apart from the
    /// other reads'. A function of a position is read once per pixel of the pass; one the vertex
    /// stage calls must not need the fragment stage (a user error).
    fn resolved_value_reads(&self, graph: &mut IrGraph) -> Result<Vec<ResolvedValueRead>> {
        let pass_size = self.size.require_producer()?;
        let mut resolved = Vec::with_capacity(self.value_reads.len());
        for (index, PassValueRead { read, value }) in self.value_reads.iter().enumerate() {
            let read_by_the_vertex_stage = declares_function(&self.vertex, &read.function);
            let points = match read.read.form {
                Form::Value => ReaderPoints::Unknown,
                _ => ReaderPoints::Grid(pass_size),
            };
            let reader = BakeReader {
                points,
                evaluations_per_point: 1.,
                has_fragment_stage: !read_by_the_vertex_stage,
            };
            let function =
                FunctionShader::of(graph, value, &read.read, ImageFilter::default(), &reader)?;
            if read_by_the_vertex_stage {
                let uses = function.fragment_stage_uses()?;
                if !uses.is_empty() {
                    return Err(needs_the_fragment_stage_error(&uses, "the vertex shader"));
                }
            }
            resolved.push(ResolvedValueRead {
                function,
                leaf_names: LeafNames {
                    uniform_variable: UNIFORM_VARIABLE,
                    prefix: format!("value{index}_"),
                },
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

    /// Both stages composed with what they read, over one prelude, so a binding both read agrees
    /// in each. The fragment stage: each read's stubs implemented by the read functions of its
    /// function, whose leaves - and its size field ([`size_field`]) - the prelude binds in the
    /// free bind group, and the texture and sampler of an image it reads as a texture of its own
    /// bound to that image's. In each stage, the stub of each single value it reads implemented
    /// by its function ([`value_read_wgsl`]), whose leaves the prelude binds too.
    fn composed_stages(
        &self,
        reads: &[ResolvedRead],
        values: &[ResolvedValueRead],
    ) -> Result<ComposedStages> {
        let size_fields: Vec<String> = (0..reads.len()).map(size_field).collect();
        let consumer_fields: Vec<(&str, &str)> = (size_fields.iter())
            .map(|field| (field.as_str(), "vec2f"))
            .collect();
        let shaders: Vec<(&FunctionShader, &LeafNames)> = (reads.iter())
            .map(|read| (&read.function, &read.leaf_names))
            .chain((values.iter()).map(|value| (&value.function, &value.leaf_names)))
            .collect();
        let prelude = prelude_wgsl_of(&shaders, &consumer_fields, &[], self.free_group)?;
        let vertex = {
            let mut composer = WgslComposer::new(&prelude)?;
            let implementations = self.add_value_reads(&mut composer, values, &self.vertex)?;
            composer.finish_with_entry(&self.vertex, &implementations)?
        };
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
        implementations.extend(self.add_value_reads(&mut composer, values, &self.fragment)?);
        let fragment = composer.finish_with_entry(&self.fragment, &implementations)?;
        Ok(ComposedStages { vertex, fragment })
    }

    /// Adds to `composer` the function implementing the stub of each single value read `stage`
    /// declares: its function called, at the scene's point of the pixel it is given where it is a
    /// function of a position. Returns the items binding the stubs.
    fn add_value_reads(
        &self,
        composer: &mut WgslComposer,
        values: &[ResolvedValueRead],
        stage: &naga::Module,
    ) -> Result<Vec<(String, PartItem)>> {
        let mut implementations = Vec::new();
        for (PassValueRead { read, .. }, resolved) in self.value_reads.iter().zip(values) {
            if !declares_function(stage, &read.function) {
                continue;
            }
            let root = resolved.function.add_to(composer, &resolved.leaf_names)?;
            let part = composer.add_part(
                &value_read_wgsl(&read.read)?,
                &[(VALUE_ROOT.to_owned(), root.into())],
                &CodeEnvironment::none(),
            )?;
            implementations.push((read.function.clone(), part.bindable_item(VALUE_READ)?));
        }
        Ok(implementations)
    }

    /// The mesh pass running `stages`, its own pins plugged as they are here, each read's
    /// bindings as the fragment stage names them, its resolution in its size field, and each
    /// single value read's as a stage calling it does - the fragment stage where both do, since
    /// one prelude declares them alike.
    fn mesh_pass(
        self,
        graph: &mut IrGraph,
        reads: &[ResolvedRead],
        values: &[ResolvedValueRead],
        stages: &ComposedStages,
    ) -> Result<HirMeshPass> {
        let names = stages.fragment.names();
        let value_names: Vec<&BindingNames> = (self.value_reads.iter())
            .map(|value| {
                if declares_function(&self.fragment, &value.read.function) {
                    names
                } else {
                    stages.vertex.names()
                }
            })
            .collect();
        // Composing drops the textures neither stage samples: none of its reads.
        let mut texture_reads = match self.texture_reads {
            TextureReads::ByName(own) => TextureReads::ByName(
                (own.into_iter())
                    .filter(|(texture, _)| {
                        [&stages.vertex, &stages.fragment]
                            .iter()
                            .any(|stage| stage.names().binding_if_kept(texture).is_some())
                    })
                    .collect(),
            ),
            all @ TextureReads::All(_) => all,
        };
        for read in reads {
            texture_reads =
                texture_reads.joined(read.function.texture_reads(&read.leaf_names, names)?)?;
        }
        for (value, value_names) in values.iter().zip(&value_names) {
            texture_reads = texture_reads.joined(
                value
                    .function
                    .texture_reads(&value.leaf_names, value_names)?,
            )?;
        }
        let mut pass = HirMeshPass::new(&stages.vertex.wgsl, &stages.fragment.wgsl, texture_reads)?;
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
        for (value, value_names) in values.iter().zip(value_names) {
            (value.function).plug_bindings(
                &mut pass,
                graph,
                &value.leaf_names,
                value_names,
                value_names,
            )?;
        }
        pass.set_vertex_end(self.vertex_end.require_producer()?);
        Ok(pass)
    }
}

/// The two stages of a [`HirLoweredShaderPass`], composed with what they read.
struct ComposedStages {
    vertex: ComposedShader,
    fragment: ComposedShader,
}

/// The uniform field holding the resolution the read of `read_index` reads, in pixels.
fn size_field(read_index: usize) -> String {
    format!("read{read_index}_size")
}

/// Whether `module` declares the function `name`.
fn declares_function(module: &naga::Module, name: &str) -> bool {
    (module.functions.iter()).any(|(_, function)| function.name.as_deref() == Some(name))
}

/// The function of [`value_read_wgsl`] implementing a single value read's stub.
const VALUE_READ: &str = "value_read";
/// The name it calls what is wired into the read by.
const VALUE_ROOT: &str = "root";

/// [`VALUE_READ`], implementing the stub of a single value read as `read`
/// (`shader_utils::value_read_stub_glsl`) by calling [`VALUE_ROOT`]: of nothing, or of the scene's
/// point at the pixel it is given, over a footprint of that pixel.
fn value_read_wgsl(read: &ValueFunctionType) -> Result<String> {
    let value_type = wgsl_type_of_code(&read.encoding)?;
    Ok(match read.form {
        Form::Value => format!("fn {VALUE_READ}() -> {value_type} {{ return {VALUE_ROOT}(); }}"),
        _ => format!(
            r"import builtin::{FOOTPRINT_MODULE}::{FOOTPRINT_VARIABLE};

fn {VALUE_READ}(pixel: vec2f, size: vec2f) -> {value_type} {{
    {FOOTPRINT_VARIABLE} = vec2f(1.0 / pixels_per_scene_unit(size));
    return {VALUE_ROOT}(scene_from_pixel(pixel, size));
}}"
        ),
    })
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

    fn vertex() -> naga::Module {
        crate::parse_wgsl::parse_wgsl_we_wrote(VERTEX, "the vertex shader").unwrap()
    }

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
            vertex(),
            reading_img(),
            TextureReads::NONE,
            vec![(read("img"), wired)],
            Vec::new(),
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
            vertex(),
            fragment,
            TextureReads::NONE,
            vec![(read("a"), a), (read("b"), b)],
            Vec::new(),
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

    /// `glsl` lowered as the stage `stage`.
    fn lowered(glsl: &str, stage: naga::ShaderStage) -> naga::Module {
        shader_utils::glsl_to_naga_module(glsl, stage, naga::FastHashMap::default()).unwrap()
    }

    /// The read of a Number through the stub `function`, as `form`.
    fn number_read(function: &str, form: Form) -> ValueRead {
        ValueRead {
            function: function.to_owned(),
            read: ValueFunctionType {
                encoding: Encoding::Number.into(),
                form,
            },
        }
    }

    /// Each stage reads a single value through its stub: data in the vertex stage, bound there
    /// alone, and in the fragment stage a function of a position, read at each pixel.
    #[test]
    fn a_lowered_shader_pass_reads_single_values_in_each_stage() {
        let vertex = lowered(
            &format!(
                r"#version 450
{}
void main() {{ gl_Position = vec4(float(gl_VertexIndex) * scale(), 0.0, 0.0, 1.0); }}",
                shader_utils::value_read_stub_glsl("scale", "float", &Form::Value).unwrap()
            ),
            naga::ShaderStage::Vertex,
        );
        let fragment = lowered(
            &format!(
                r"#version 450
layout(location = 0) out vec4 color;
{}
void main() {{ color = vec4(shade(gl_FragCoord.xy, vec2(8.0))); }}",
                shader_utils::value_read_stub_glsl(
                    "shade",
                    "float",
                    &Form::FUNCTION_OF_A_POSITION_2D
                )
                .unwrap()
            ),
            naga::ShaderStage::Fragment,
        );
        let mut graph = HirGraph::new();
        let render_size = graph.render_size();
        let scale = graph
            .add_node(HirConstant::new(slots::prelude::NumberValue(0.5)))
            .into_output_pin();
        let shade = {
            let function = HirValueFunction::new(
                "fn main(position: vec2f) -> f32 { return length(position); }",
                "main",
                ValueFunctionType {
                    encoding: Encoding::Number.into(),
                    form: Form::FUNCTION_OF_A_POSITION_2D,
                },
                Vec::new(),
                CodeEnvironment::none(),
            )
            .unwrap();
            graph.add_node(function).into_output_pin()
        };
        let mut pass = HirLoweredShaderPass::new(
            vertex,
            fragment,
            TextureReads::NONE,
            Vec::new(),
            vec![
                (number_read("scale", Form::Value), scale),
                (number_read("shade", Form::FUNCTION_OF_A_POSITION_2D), shade),
            ],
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

    /// The vertex stage reads at no pixel: a function of a position it reads is a bug of its
    /// caller.
    #[test]
    fn the_vertex_stage_reads_no_function_of_a_position() {
        let vertex = lowered(
            &format!(
                r"#version 450
{}
void main() {{ gl_Position = vec4(shade(vec2(0.0), vec2(1.0))); }}",
                shader_utils::value_read_stub_glsl(
                    "shade",
                    "float",
                    &Form::FUNCTION_OF_A_POSITION_2D
                )
                .unwrap()
            ),
            naga::ShaderStage::Vertex,
        );
        let mut graph = HirGraph::new();
        let shade = graph
            .add_node(HirConstant::new(slots::prelude::NumberValue(0.5)))
            .into_output_pin();
        assert!(
            HirLoweredShaderPass::new(
                vertex,
                reading_img(),
                TextureReads::NONE,
                Vec::new(),
                vec![(number_read("shade", Form::FUNCTION_OF_A_POSITION_2D), shade)],
                Stored::SRGB_U8_STRAIGHT.into(),
            )
            .is_err()
        );
    }
}
