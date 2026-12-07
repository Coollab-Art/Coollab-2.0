//! A pass of foreign code no function can be - an ISF with a vertex shader of its own, or reading
//! an image as a texture - reading each of its image inputs it can as a function of a position:
//! what is wired into the input is composed where the code calls the input's read functions
//! (`foreign_reads.rs`), in the one shader the foreign code is the entry of, so a shape wired into
//! it is read as code, never baked, at any resolution the code asks for.

use super::foreign_reads::{
    SampledImage, add_read_functions, filtered_at_levels, foreign_read_type,
};
use super::function_shader::{
    FilteredAs, FunctionShader, ImageFilter, ImageLevels, LeafNames, UNIFORM_STRUCT,
    UNIFORM_VARIABLE, shared_prelude_wgsl,
};
use super::{HirInitialColorAttachment, HirMeshPass, TextureReads, UniformFields};
use crate::glsl_uniform_block::GlslUniformBlock;
use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::ShaderInterface;
use crate::wgsl_composer::{CodeEnvironment, ComposedShader, PartItem, WgslComposer};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use shader_utils::{ReadLevels, naga_module_to_wgsl};
use slots::{Encoding, Role, ValueType};
use utils::{Result, ResultExt};

/// An image input a foreign shader reads through its read functions.
#[derive(Debug, Clone)]
struct ForeignRead {
    /// The input's name in the code, which its read functions are named after.
    image: String,
    levels: ReadLevels,
    function: InputPin<TypedAtConstruction>,
}

/// A uniform field of the foreign shader, as its caller declared it.
#[derive(Debug, Clone)]
struct DeclaredField {
    name: String,
    taken_value_type: ValueType,
    encoding: Encoding,
    role: Option<Role>,
}

/// One render pass of foreign code into an image of `size`, through the vertex stage given, which
/// reads none of the images read as functions. Its pins are the foreign shader's own bindings and
/// uniform fields, reflected, then one per image it reads as a function ([`Self::add_read`]),
/// named after the image. An image read at the level it picks (`ReadLevels::Explicit`) is read at
/// the level its footprint gives, from what `HirFilteredAtLevels` reads. Code read with no
/// resolution of its own reads the unit's render size, which the unit then takes
/// (`IrGraph::render_size`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirForeignPass {
    pub label: Option<String>,
    /// The size of the image it renders, in pixels.
    pub size: InputPin<DtyImageSize>,
    pub vertex_end: InputPin<DtyCount>,
    vertex_wgsl: String,
    fragment: naga::Module,
    /// The first bind group neither stage binds, which the functions it reads are bound in.
    free_group: u32,
    /// What each texture of the foreign shader's own reads.
    texture_reads: TextureReads,
    interface: ShaderInterface,
    inputs: Vec<InputPin<TypedAtConstruction>>,
    declared_fields: Vec<DeclaredField>,
    #[hir_node(pin_in = "function")]
    reads: Vec<ForeignRead>,
    #[hir_node(pin_group)]
    target: ColorTarget,
}

/// A read's function, resolved in the graph, how the shader names its leaves, and what gives its
/// resolution: the image it samples, or the render size for code.
struct ResolvedRead {
    function: FunctionShader,
    names: LeafNames,
    size: OutputPin<DtyImageSize>,
}

impl HirForeignPass {
    /// `fragment` is the foreign shader, declaring the read functions of the images it reads as
    /// functions as stubs; it renders into `target`. Errs where the shaders' interface cannot be
    /// reflected.
    pub fn new(
        vertex_wgsl: &str,
        fragment: naga::Module,
        texture_reads: TextureReads,
        target: ColorTarget,
    ) -> Result<Self> {
        let vertex = crate::parse_wgsl::parse_wgsl_we_wrote(vertex_wgsl, "the vertex shader")?;
        // Reflected as the WGSL its expansion writes, which names what the foreign code leaves
        // unnamed (a uniform block with no instance name) as the vertex stage's WGSL does: the
        // pins are those of the pass it expands into.
        let fragment_as_written = crate::parse_wgsl::parse_wgsl_we_wrote(
            &naga_module_to_wgsl(&fragment)
                .internal_context("writing a foreign fragment shader")?,
            "the fragment shader",
        )?;
        let (interface, inputs) = ShaderInterface::reflect(
            &[
                (&vertex, wgpu::ShaderStages::VERTEX),
                (&fragment_as_written, wgpu::ShaderStages::FRAGMENT),
            ],
            Self::DECLARED_PIN_NAMES,
            texture_reads.clone(),
            &[],
        )?;
        let free_group = [&vertex, &fragment]
            .iter()
            .flat_map(|module| module.global_variables.iter())
            .filter_map(|(_, global)| global.binding.as_ref().map(|binding| binding.group + 1))
            .max()
            .unwrap_or(0);
        Ok(hir_foreign_pass_with_pins!({
            label: None,
            vertex_wgsl: vertex_wgsl.to_owned(),
            fragment,
            free_group,
            texture_reads,
            interface,
            inputs,
            declared_fields: Vec::new(),
            reads: Vec::new(),
            target,
        }))
    }

    /// Reads the image `image` through its read functions, at the levels `levels` says, from
    /// `producer`, a function of a position or an image: adds its pin, named after it.
    pub fn add_read(
        &mut self,
        image: &str,
        levels: ReadLevels,
        producer: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        let mut function = InputPin::new_typed(image, foreign_read_type().pin_type());
        function.connect(producer)?;
        self.reads.push(ForeignRead {
            image: image.to_owned(),
            levels,
            function,
        });
        Ok(())
    }

    /// Declares each field of `block`, the uniform block of the foreign shader's own fields - the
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

impl DataOutputNode for HirForeignPass {
    fn data_type(&self) -> DataType {
        DataType::Slot(slots::SlotType::Leaf(self.target.image_type().clone()))
    }
}

impl UniformFields for HirForeignPass {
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

impl TypedHirNode for HirForeignPass {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let pass_size = self.size.require_producer()?;
        let reads = self.read_functions(graph)?;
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

impl HirForeignPass {
    /// Each read's function, resolved in `graph`, its leaves named apart from the other reads'.
    // TODO(Compiler) a heavy function read at many taps (a blur reading code) is composed and run
    // at each: baking it once may cost less, which step 7's cost model decides.
    fn read_functions(&self, graph: &mut IrGraph) -> Result<Vec<ResolvedRead>> {
        let read_type = foreign_read_type();
        let mut resolved = Vec::with_capacity(self.reads.len());
        for (index, read) in self.reads.iter().enumerate() {
            // Read as its host reads an image (`FilteredAs`).
            let (pin, reading) = match read.levels {
                ReadLevels::Implicit => (
                    read.function.clone(),
                    (ImageLevels::Base, FilteredAs::Stored),
                ),
                ReadLevels::Explicit => {
                    let label = format!("'{}'", read.image);
                    let filtered = filtered_at_levels(graph, &read.function, Some(&label))?;
                    let mut pin = InputPin::new_typed(read.image.clone(), read_type.pin_type());
                    pin.connect(filtered)?;
                    (
                        pin,
                        (ImageLevels::ByFootprint, FilteredAs::ClampedPremultiplied),
                    )
                }
            };
            let function = FunctionShader::of_at_levels(
                graph,
                &pin,
                &read_type,
                ImageFilter::Hardware,
                reading,
            )?;
            let size = match function.sampled_image() {
                Some(image) => graph.add_node(HirImageSize::new(image)),
                None => graph.render_size(),
            };
            resolved.push(ResolvedRead {
                function,
                names: LeafNames {
                    uniform_variable: UNIFORM_VARIABLE,
                    prefix: format!("read{index}_"),
                },
                size,
            });
        }
        Ok(resolved)
    }

    /// The foreign fragment shader composed with what it reads: each read's stubs implemented by
    /// the read functions of its function, whose leaves - and its size field ([`size_field`]) -
    /// the prelude binds in the free bind group.
    fn composed_fragment(&self, reads: &[ResolvedRead]) -> Result<ComposedShader> {
        let size_fields: Vec<String> = (0..reads.len()).map(size_field).collect();
        let consumer_fields: Vec<(&str, &str)> = (size_fields.iter())
            .map(|field| (field.as_str(), "vec2f"))
            .collect();
        let shaders: Vec<(&FunctionShader, &LeafNames)> = (reads.iter())
            .map(|read| (&read.function, &read.names))
            .collect();
        let prelude = shared_prelude_wgsl(&shaders, &consumer_fields, &[], self.free_group)?;
        let mut composer = WgslComposer::new(&prelude)?;
        let mut implementations = Vec::new();
        for ((read, resolved), field) in self.reads.iter().zip(reads).zip(&size_fields) {
            let root = resolved.function.add_to(&mut composer, &resolved.names)?;
            let size = composer
                .add_part(
                    &format!("fn size() -> vec2f {{ return {UNIFORM_VARIABLE}.{field}; }}"),
                    &[],
                    &CodeEnvironment::none(),
                )?
                .function("size")?;
            let sampled = (resolved.function.sampled_image_binding(&resolved.names))
                .map(|texture| SampledImage::of(texture, UNIFORM_VARIABLE, ImageFilter::Hardware));
            implementations.extend(add_read_functions(
                &mut composer,
                &read.image,
                root,
                size,
                sampled.as_ref(),
                (read.levels, SamplerFilter::Linear),
            )?);
        }
        let bound: Vec<(&str, PartItem)> = (implementations.iter())
            .map(|(name, item)| (name.as_str(), *item))
            .collect();
        composer.finish_with_entry(&self.fragment, &bound)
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
                texture_reads.joined(read.function.texture_reads(&read.names, names)?)?;
        }
        let mut pass = HirMeshPass::new(&self.vertex_wgsl, &fragment.wgsl, texture_reads)?;
        pass.label = self.label;
        for field in self.declared_fields {
            pass.declare_uniform_field_taking(
                &field.name,
                field.taken_value_type,
                field.encoding,
                field.role,
            )?;
        }
        for input in &self.inputs {
            if let Some(producer) = input.producer() {
                pass.input_pin(&input.name)?.connect(producer)?;
            }
        }
        for (index, read) in reads.iter().enumerate() {
            // One stage, the fragment's, declares both its fields and its bindings.
            (read.function).plug_bindings(&mut pass, graph, &read.names, names, names)?;
            let field = names.member(UNIFORM_STRUCT, &size_field(index))?;
            pass.declare_uniform_field(field, Encoding::Vector2, None)?;
            pass.input_pin(field)?
                .connect(read.size.into_output_pin())?;
        }
        pass.set_vertex_end(self.vertex_end.require_producer()?);
        Ok(pass)
    }
}

/// The uniform field holding the resolution the read of this index reads, in pixels.
fn size_field(read: usize) -> String {
    format!("read{read}_size")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::HirLoadImage;
    use crate::test_utils::{compile_blocking, image_function};
    use runtime::operations::prelude::Operation;
    use slots::prelude::{IntegerValue, PathValue};
    use slots::{AlphaEncoding, Stored};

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
    vec2 size = vec2(_coollab_size_img(0));
    color = _coollab_read_img(gl_FragCoord.xy / size, 1.0)
        + _coollab_read_at_img(vec2(0.5), vec2(0.25))
        + vec4(float(_coollab_levels_img()));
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

    /// The pass reading `wired` through `img` at `levels`, codegened; how many mip chains it
    /// builds.
    fn mip_chains_reading(
        wired: impl FnOnce(&mut HirGraph) -> OutputPin<TypedAtConstruction>,
        levels: ReadLevels,
    ) -> usize {
        let mut graph = HirGraph::new();
        let render_size = graph.render_size();
        let mut pass = HirForeignPass::new(
            VERTEX,
            reading_img(),
            TextureReads::NONE,
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        let wired = wired(&mut graph);
        pass.add_read("img", levels, wired).unwrap();
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let output = graph.add_node(pass);
        graph.set_output(output);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        (executable.entry_function().code.operations.iter())
            .filter(|operation| matches!(operation, Operation::Mipmapped(_)))
            .count()
    }

    fn disk(graph: &mut HirGraph, wgsl: &str) -> OutputPin<TypedAtConstruction> {
        graph
            .add_node(image_function(
                wgsl,
                Encoding::linear_color(AlphaEncoding::Premultiplied),
            ))
            .into_output_pin()
    }

    fn image(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
        let mut load = HirLoadImage::new();
        load.path
            .connect(graph.add_node(HirConstant::new(PathValue::new("dummy.png"))));
        graph.add_node(load).into_output_pin()
    }

    const SHARP_DISK: &str =
        "fn main(position: vec2f) -> vec4f { return vec4f(step(length(position), 0.5)); }";
    const FILTERED_DISK: &str = "fn main(position: vec2f) -> vec4f { return vec4f(smoothstep(0.5 + footprint(), 0.5, length(position))); }";

    /// Code is composed where the shader reads: nothing is baked, unless the shader picks a
    /// coarser level than code ignoring its footprint can give, which is then baked with levels.
    #[test]
    fn a_foreign_shader_reads_a_function_as_code_and_bakes_it_only_for_its_levels() {
        assert_eq!(
            mip_chains_reading(|graph| disk(graph, SHARP_DISK), ReadLevels::Implicit),
            0
        );
        assert_eq!(
            mip_chains_reading(|graph| disk(graph, FILTERED_DISK), ReadLevels::Explicit),
            0
        );
        assert_eq!(
            mip_chains_reading(|graph| disk(graph, SHARP_DISK), ReadLevels::Explicit),
            1
        );
    }

    /// An image wired in is sampled; read at the levels its reads pick, it has them.
    #[test]
    fn a_foreign_shader_reads_an_image_wired_in_at_the_levels_it_picks() {
        assert_eq!(mip_chains_reading(image, ReadLevels::Implicit), 0);
        assert_eq!(mip_chains_reading(image, ReadLevels::Explicit), 1);
    }

    /// Each read composes a shader of its own, uniforms of the same names included: linked into
    /// one pass, they stay apart.
    #[test]
    fn a_foreign_shader_reads_two_functions() {
        let glsl = format!(
            r"#version 450
layout(location = 0) out vec4 color;
{}
{}
void main() {{
    vec2 uv = gl_FragCoord.xy / vec2(_coollab_size_a(0));
    color = _coollab_read_a(uv, 1.0) + _coollab_read_b(uv / vec2(_coollab_size_b(0)), 1.0);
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
        let mut pass = HirForeignPass::new(
            VERTEX,
            fragment,
            TextureReads::NONE,
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        let a = disk(&mut graph, SHARP_DISK);
        let b = image(&mut graph);
        pass.add_read("a", ReadLevels::Implicit, a).unwrap();
        pass.add_read("b", ReadLevels::Implicit, b).unwrap();
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let output = graph.add_node(pass);
        graph.set_output(output);
        compile_blocking(Box::new(graph)).unwrap();
    }
}
