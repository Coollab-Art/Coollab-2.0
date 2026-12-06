//! A pass of foreign code - an ISF's, a Shadertoy's - reading each of its image inputs as a
//! function of a position: what is wired into the input is composed where the code calls the
//! input's read functions (`shader_utils::rewrite_image_reads`), so a shape wired into it is read
//! as code, never baked, at any resolution the code asks for.

use super::function_shader::{
    FOOTPRINT_VARIABLE, FunctionShader, ImageFilter, UNIFORM_STRUCT, UNIFORM_VARIABLE,
};
use super::{HirInitialColorAttachment, HirMeshPass, TextureReads, UniformFields};
use crate::glsl_uniform_block::GlslUniformBlock;
use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use crate::shader_interface::ShaderInterface;
use crate::wgsl_composer::{WrittenNames, link_foreign_shader};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use shader_utils::{
    ReadLevels, foreign_read_encoding, image_levels_function_name, image_read_at_function_name,
    image_read_function_name, image_size_function_name, naga_module_to_wgsl,
};
use slots::prelude::ColorValue;
use slots::{
    AcceptedEncodings, AlphaEncoding, Encoding, Form, ResolutionSource, Role, SampleType,
    StorageFormats, StorageRequirement, ValueType,
};
use utils::{Result, ResultExt};

/// The uniform field of a read's shader holding the resolution of what it reads, in pixels.
const SIZE_FIELD: &str = "read_size";

/// What a foreign shader reads of an image input: a colour in sRGB with straight alpha, an
/// overshoot kept, as its host uploads one (`shader_utils::foreign_image_accepts`).
pub fn foreign_read_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: foreign_read_encoding(),
        form: Form::IMAGE,
    }
}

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
    takes: ValueType,
    encoding: Encoding,
    role: Option<Role>,
}

/// One render pass of foreign code into an image of `size`, through the vertex stage given, which
/// reads none of the images read as functions. Its pins are the foreign shader's own bindings and
/// uniform fields, reflected, then one per image it reads as a function ([`Self::add_read`]),
/// named after the image. An image read at the level it picks (`ReadLevels::Explicit`) is read at
/// the level its footprint gives; a function wired there that does not filter itself
/// (`FunctionShader::filters_itself`) is read as an image (`HirAsImage`), which `insert_bakes`
/// bakes at the render size, so it has levels. Code read with no resolution of its own reads the
/// unit's render size, which the unit then takes (`IrGraph::render_size`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirForeignPass {
    pub label: Option<String>,
    /// The size of the image it renders, in pixels.
    pub size: InputPin<DtyImageSize>,
    pub vertex_end: InputPin<DtyCount>,
    vertex_wgsl: String,
    fragment: naga::Module,
    /// What each texture of the foreign shader's own reads, by binding name.
    texture_reads: Vec<(String, AcceptedEncodings)>,
    interface: ShaderInterface,
    inputs: Vec<InputPin<TypedAtConstruction>>,
    declared_fields: Vec<DeclaredField>,
    #[hir_node(pin_in = "function")]
    reads: Vec<ForeignRead>,
    #[hir_node(pin_group)]
    target: ColorTarget,
}

impl HirForeignPass {
    /// `fragment` is the foreign shader, declaring the read functions of the images it reads as
    /// functions as stubs; it renders into `target`. Errs where the shaders' interface cannot be
    /// reflected.
    pub fn new(
        vertex_wgsl: &str,
        fragment: naga::Module,
        texture_reads: Vec<(String, AcceptedEncodings)>,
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
            TextureReads::ByName(texture_reads.clone()),
            &[],
        )?;
        Ok(hir_foreign_pass_with_pins!({
            label: None,
            vertex_wgsl: vertex_wgsl.to_owned(),
            fragment,
            texture_reads,
            interface,
            inputs,
            declared_fields: Vec::new(),
            reads: Vec::new(),
            target,
        }))
    }

    /// Reads the image `image` through its read functions, at the levels `levels` says: adds its
    /// pin, named after it, taking a function of a position or an image.
    pub fn add_read(&mut self, image: &str, levels: ReadLevels) {
        self.reads.push(ForeignRead {
            image: image.to_owned(),
            levels,
            function: InputPin::new_typed(image, foreign_read_type().pin_type()),
        });
    }

    /// Plugs each field of `block` into its uniform pin, what it takes and stores declared first.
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
            takes,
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
        let read_type = foreign_read_type();
        // Each read's function, and what gives its resolution.
        let mut functions = Vec::with_capacity(self.reads.len());
        for read in &self.reads {
            let mut function =
                FunctionShader::of(graph, &read.function, &read_type, ImageFilter::Hardware)?;
            if read.levels == ReadLevels::Explicit {
                if !function.filters_itself()? {
                    let image = read_as_image_with_levels(graph, &read.function)?;
                    let mut pin = InputPin::new_typed(read.image.clone(), read_type.pin_type());
                    pin.connect(image)?;
                    function = FunctionShader::of(graph, &pin, &read_type, ImageFilter::Hardware)?;
                }
                function = function.sampling_levels_by_footprint();
            }
            let size = match function.sampled_image() {
                Some(image) => graph.add_node(HirImageSize::new(image)),
                None => graph.render_size(),
            };
            functions.push((function, size));
        }
        let mut composed = Vec::with_capacity(functions.len());
        for ((function, _), read) in functions.iter().zip(&self.reads) {
            let clamps_to_its_edge = function.sampled_image().is_some();
            let shader = function.compose(&[(SIZE_FIELD, "vec2f")], |written, root| {
                adapters_wgsl(written, root, clamps_to_its_edge)
            })?;
            let implemented = vec![
                (
                    image_read_function_name(&read.image),
                    "foreign_read".to_owned(),
                ),
                (
                    image_read_at_function_name(&read.image),
                    "foreign_read_at".to_owned(),
                ),
                (
                    image_size_function_name(&read.image),
                    "foreign_size".to_owned(),
                ),
                (
                    image_levels_function_name(&read.image),
                    "foreign_levels".to_owned(),
                ),
            ];
            composed.push((shader, implemented));
        }
        let vertex =
            crate::parse_wgsl::parse_wgsl_we_wrote(&self.vertex_wgsl, "the vertex shader")?;
        let free_group = [&vertex, &self.fragment]
            .iter()
            .flat_map(|module| module.global_variables.iter())
            .filter_map(|(_, global)| global.binding.as_ref().map(|binding| binding.group + 1))
            .max()
            .unwrap_or(0);
        let (fragment, linked) = link_foreign_shader(
            &self.fragment,
            &(composed.iter())
                .map(|(shader, implemented)| (shader, implemented.clone()))
                .collect::<Vec<_>>(),
            free_group,
        )?;
        let fragment_wgsl = naga_module_to_wgsl(&fragment)
            .internal_context("writing a foreign shader linked with the functions it reads")?;
        let names: Vec<_> = linked
            .iter()
            .map(|linked| linked.names_in(&fragment))
            .collect();

        let mut texture_reads = self.texture_reads;
        for ((function, _), names) in functions.iter().zip(&names) {
            if let TextureReads::ByName(reads) = function.texture_reads(names)? {
                texture_reads.extend(reads);
            }
        }
        let mut pass = HirMeshPass::new(
            &self.vertex_wgsl,
            &fragment_wgsl,
            TextureReads::ByName(texture_reads),
        )?;
        pass.label = self.label;
        for field in self.declared_fields {
            pass.declare_uniform_field_taking(
                &field.name,
                field.takes,
                field.encoding,
                field.role,
            )?;
        }
        for input in &self.inputs {
            if let Some(producer) = input.producer() {
                pass.input_pin(&input.name)?.connect(producer)?;
            }
        }
        for ((function, size), names) in functions.iter().zip(&names) {
            function.plug_bindings(&mut pass, graph, names, names)?;
            let field = names.member(UNIFORM_STRUCT, SIZE_FIELD)?;
            pass.declare_uniform_field(field, Encoding::Vector2, None)?;
            pass.input_pin(field)?.connect(size.into_output_pin())?;
        }
        pass.set_vertex_end(self.vertex_end.require_producer()?);
        let attachment = {
            let mut attachment = HirInitialColorAttachment::new(self.target.clone());
            attachment.size.connect(pass_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let output = pass.sole_color_output("color")?;
        pass.add_color_target(output.clone(), self.target, None, attachment)?;
        graph.add_node(pass)?.output_pin_named(&output)
    }
}

/// What is wired into `function`, read as an image in linear light, premultiplied - which
/// `insert_bakes` bakes at the render size - so it has levels to read.
fn read_as_image_with_levels(
    graph: &mut IrGraph,
    function: &InputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let storage = StorageRequirement::new(
        StorageFormats::Sampled(SampleType::Float { filterable: true }),
        ResolutionSource::RenderSize,
    );
    let mut image = HirAsImage::new(
        DataType::COLOR_IMAGE,
        AcceptedEncodings::only(Encoding::linear_color(AlphaEncoding::Premultiplied)),
        storage,
    )?;
    image.label = Some(format!("'{}' read at its levels", function.name));
    image.image.connect(function.require_producer()?)?;
    Ok(graph.add_node(image))
}

/// The four functions implementing an image's read functions (`shader_utils::image_read_stubs_glsl`)
/// by calling `root`, the function wired into it, at the point of its frame a GL normalized
/// coordinate (`(0, 0)` bottom-left) reads, over the frame of `read_size`: the image's own, or the
/// render size for code with none. An image is clamped to its edge texels, as a foreign host
/// samples one; code is read past its edge. Then an entry point calling them, so they are kept.
fn adapters_wgsl(written: &WrittenNames, root: &str, clamps_to_its_edge: bool) -> Result<String> {
    let inputs = written.prelude_item(UNIFORM_VARIABLE)?;
    let size = format!(
        "{inputs}.{}",
        written.prelude_member(UNIFORM_STRUCT, SIZE_FIELD)?
    );
    let footprint = written.prelude_item(FOOTPRINT_VARIABLE)?;
    let scene_from_uv = written.prelude_item("scene_from_uv")?;
    let texture_uv = if clamps_to_its_edge {
        "clamp(vec2f(uv.x, 1.0 - uv.y), 0.5 / size, 1.0 - 0.5 / size)"
    } else {
        "vec2f(uv.x, 1.0 - uv.y)"
    };
    Ok(format!(
        r"
fn foreign_read_at(uv: vec2f, footprint_uv: vec2f) -> vec4f {{
    let size = {size};
    // A uv spans the frame's width and its height, 2 units high.
    {footprint} = footprint_uv * vec2f(2.0 * size.x / size.y, 2.0);
    return {root}({scene_from_uv}({texture_uv}, size));
}}

fn foreign_read(uv: vec2f, footprint_scale: f32) -> vec4f {{
    // As a GPU picks a level: by how much the uv changes between neighbouring fragments. The
    // scale is capped, so a huge bias where the uv does not change reads the finest level, as
    // a GPU does, rather than NaN.
    let change = max(abs(dpdx(uv)), abs(dpdy(uv)));
    return foreign_read_at(uv, change * min(footprint_scale, 1e30));
}}

fn foreign_size(level: i32) -> vec2<i32> {{
    return max(vec2<i32>({size}) >> vec2<u32>(u32(max(level, 0))), vec2<i32>(1));
}}

fn foreign_levels() -> i32 {{
    return i32(floor(log2(max({size}.x, {size}.y)))) + 1;
}}

@fragment
fn keep_the_read_functions() -> @location(0) vec4f {{
    return foreign_read(vec2f(0.0), 1.0) + vec4f(f32(foreign_size(0).x + foreign_levels()));
}}
"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::HirLoadImage;
    use crate::test_utils::{compile_blocking, image_function};
    use runtime::operations::prelude::Operation;
    use slots::Stored;
    use slots::prelude::{IntegerValue, PathValue};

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
            Vec::new(),
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        pass.add_read("img", levels);
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let wired = wired(&mut graph);
        pass.input_pin("img").unwrap().connect(wired).unwrap();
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
            Vec::new(),
            Stored::SRGB_U8_STRAIGHT.into(),
        )
        .unwrap();
        pass.add_read("a", ReadLevels::Implicit);
        pass.add_read("b", ReadLevels::Implicit);
        pass.size.connect(render_size);
        pass.vertex_end
            .connect(graph.add_node(HirConstant::new(IntegerValue(3))));
        let a = disk(&mut graph, SHARP_DISK);
        let b = image(&mut graph);
        pass.input_pin("a").unwrap().connect(a).unwrap();
        pass.input_pin("b").unwrap().connect(b).unwrap();
        let output = graph.add_node(pass);
        graph.set_output(output);
        compile_blocking(Box::new(graph)).unwrap();
    }
}
