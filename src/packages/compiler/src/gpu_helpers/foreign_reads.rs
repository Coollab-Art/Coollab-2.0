//! How foreign code - an ISF's - reads an image input through the read functions its reads were
//! rewritten into (`shader_utils::rewrite_image_reads`): four adapters calling the function wired
//! into the input at the point of the frame a GL normalized coordinate reads, each a part of the
//! one composer the foreign code is a part or the entry of. And the two composites deciding what
//! the adapters read: the function itself, or a bake of it with levels; and its resolution.

use super::FunctionShader;
use super::function_shader::{FOOTPRINT_VARIABLE, ImageFilter, ImageSpanNames};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::*;
use crate::pin::*;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, WgslComposer};
use runtime::operations::prelude::*;
use shader_utils::{ImageReadFunction, ReadLevels, foreign_read_encoding};
use slots::{
    AcceptedEncodings, AlphaEncoding, Form, InheritedRole, ResolutionSource, StorageFormats,
    StorageRequirement, Stored,
};
use utils::Result;

/// What a foreign shader reads of an image input: a colour in sRGB with straight alpha, an
/// overshoot kept, as its host uploads one (`shader_utils::foreign_image_accepts`).
pub fn foreign_read_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: foreign_read_encoding(),
        form: Form::IMAGE,
    }
}

/// The name the read functions of an image call what is wired into it by.
const ROOT: &str = "root";

/// An image sampled where foreign code reads it: its texture, and the corners of the region of the
/// scene it spans, as WGSL expressions of the prelude.
pub(crate) struct SampledImage {
    texture: String,
    region_min: String,
    region_max: String,
}

impl SampledImage {
    /// The image sampled from `texture`, its span the fields of `uniform_variable` its sampling
    /// filtered by `filter` reads (`ImageSpanNames`).
    pub(crate) fn of(texture: String, uniform_variable: &str, filter: ImageFilter) -> Self {
        let span = ImageSpanNames::of(&texture, filter);
        Self {
            region_min: format!("{uniform_variable}.{}", span.region_min),
            region_max: format!("{uniform_variable}.{}", span.region_max),
            texture,
        }
    }
}
/// The name they call its resolution by, in pixels.
const SIZE: &str = "size";

/// Adds to `composer` the four functions implementing the read functions of an image
/// (`shader_utils::image_read_stubs_glsl`), each under the stub's name for `image`, by calling
/// `root`, the function wired into it - a function of a 2D position - at the point of its frame a
/// GL normalized coordinate (`(0, 0)` bottom-left) reads, over the frame of `size`, a function
/// returning its resolution: an image's own, the render size for code. An image `sampled` is read
/// over the region it spans, clamped to its edge texels, as a foreign host samples one, and has
/// the levels its texture has - one where the reads pick none, `levels`, so querying them asks for
/// no mip chain; code is read over the frame, past its edge, and has the levels of a mipmapped
/// image of its size. Read through `filter`: `Nearest` reads each texel of its size
/// whole. The prelude declares [`FOOTPRINT_VARIABLE`] and the frame's functions.
pub(crate) fn add_read_functions(
    composer: &mut WgslComposer,
    image: &str,
    root: PartFunction,
    size: PartFunction,
    sampled: Option<&SampledImage>,
    (levels, filter): (ReadLevels, SamplerFilter),
) -> Result<Vec<(String, PartItem)>> {
    let part = composer.add_part(
        &read_functions_wgsl(sampled, levels, filter),
        &[(ROOT, root.into()), (SIZE, size.into())],
        &CodeEnvironment::none(),
    )?;
    (ImageReadFunction::ALL.iter())
        .map(|function| {
            let implementation = part.bindable_item(adapter_name(*function))?;
            Ok((function.name(image), implementation))
        })
        .collect()
}

/// The function of [`read_functions_wgsl`] implementing `function`.
fn adapter_name(function: ImageReadFunction) -> &'static str {
    match function {
        ImageReadFunction::Read => "foreign_read",
        ImageReadFunction::ReadAt => "foreign_read_at",
        ImageReadFunction::Size => "foreign_size",
        ImageReadFunction::Levels => "foreign_levels",
    }
}

/// The four functions of [`add_read_functions`], calling [`ROOT`] and [`SIZE`].
fn read_functions_wgsl(
    sampled: Option<&SampledImage>,
    levels: ReadLevels,
    filter: SamplerFilter,
) -> String {
    let clamped_uv = "clamp(uv, 0.5 / size, 1.0 - 0.5 / size)";
    // Where a uv reads, what it spans in the scene, and the levels.
    let (read_uv, position, extent, levels) = match sampled {
        Some(SampledImage {
            texture,
            region_min: min,
            region_max: max,
        }) => (
            clamped_uv,
            format!("scene_from_uv_in_region(vec2f(read_uv.x, 1.0 - read_uv.y), {min}, {max})"),
            format!("abs({max} - {min})"),
            match levels {
                ReadLevels::Explicit => format!("i32(textureNumLevels({texture}))"),
                ReadLevels::Implicit => "1".to_owned(),
            },
        ),
        // The frame's width and its height, 2 units high.
        None => (
            "uv",
            "scene_from_gl_uv(read_uv, size)".to_owned(),
            "vec2f(2.0 * size.x / size.y, 2.0)".to_owned(),
            format!("i32(floor(log2(max({SIZE}().x, {SIZE}().y)))) + 1"),
        ),
    };
    let read_uv = match filter {
        SamplerFilter::Linear => read_uv.to_owned(),
        // The centre of the texel it falls in.
        SamplerFilter::Nearest => format!("(floor({read_uv} * size) + 0.5) / size"),
    };
    format!(
        r"
fn foreign_read_at(uv: vec2f, footprint_uv: vec2f) -> vec4f {{
    let size = {SIZE}();
    {FOOTPRINT_VARIABLE} = footprint_uv * {extent};
    let read_uv = {read_uv};
    return {ROOT}({position});
}}

fn foreign_read(uv: vec2f, footprint_scale: f32) -> vec4f {{
    // As a GPU picks a level: by how much the uv changes between neighbouring fragments. The
    // scale is capped, so a huge bias where the uv does not change reads the finest level, as
    // a GPU does, rather than NaN.
    let change = max(abs(dpdx(uv)), abs(dpdy(uv)));
    return foreign_read_at(uv, change * min(footprint_scale, 1e30));
}}

fn foreign_size(level: i32) -> vec2<i32> {{
    return max(vec2<i32>({SIZE}()) >> vec2<u32>(u32(max(level, 0))), vec2<i32>(1));
}}

fn foreign_levels() -> i32 {{
    return {levels};
}}
"
    )
}

/// What a foreign shader reads an image input through, at the levels it picks, from the function
/// wired into `function`: that function where it filters itself at the footprint it is read over
/// (`FunctionShader::filters_itself`: its code reads `footprint()`, or it is an image, which has
/// levels), else it read as an image in linear light, premultiplied, which `insert_bakes` bakes at
/// the render size with levels.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirFilteredAtLevels {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
}

impl Default for HirFilteredAtLevels {
    fn default() -> Self {
        Self {
            label: None,
            function: InputPin::new_typed("function", foreign_read_type().pin_type()),
        }
    }
}

impl HirFilteredAtLevels {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("function", self.pin_type())]
    }
}

impl DynOutputNode for HirFilteredAtLevels {
    fn pin_type(&self) -> PinType {
        foreign_read_type().pin_type()
    }
}

impl TypedHirNode for HirFilteredAtLevels {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        filtered_at_levels(graph, &self.function, self.label.as_deref())
    }
}

/// What [`HirFilteredAtLevels`] expands into, read from what is wired into `function`; its bake
/// labelled after `label`.
pub(super) fn filtered_at_levels(
    graph: &mut IrGraph,
    function: &InputPin<TypedAtConstruction>,
    label: Option<&str>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let wired = function.require_producer()?;
    let shader = FunctionShader::of(graph, function, &foreign_read_type(), ImageFilter::Hardware)?;
    if shader.filters_itself()? {
        return Ok(wired);
    }
    // One format, so the bake is known to hold what it is baked as, which its reader, reading it as
    // it stores it, converts from.
    let working = Stored::working_color(AlphaEncoding::Premultiplied);
    let storage = StorageRequirement::new(
        StorageFormats::One(working.format()),
        ResolutionSource::RenderSize,
    );
    let mut image = HirAsImage::new(
        DataType::COLOR_IMAGE,
        AcceptedEncodings::only(working.encoding()),
        storage,
    )?;
    image.label = Some(format!(
        "{} read at its levels",
        label.unwrap_or("a function")
    ));
    image.image.connect(wired)?;
    Ok(graph.add_node(image))
}

/// The resolution a foreign shader reads the function wired into `function` at - what its
/// `IMG_SIZE`, `textureSize` and `texelFetch`'s grid read: an image's own size, else the render
/// size.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirForeignReadSize {
    pub label: Option<String>,
    pub function: InputPin<TypedAtConstruction>,
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl Default for HirForeignReadSize {
    fn default() -> Self {
        hir_foreign_read_size_with_pins!({
            label: None,
            function: InputPin::new_typed("function", foreign_read_type().pin_type()),
        })
    }
}

impl HirForeignReadSize {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::IMAGE_SIZE)]
    }
}

impl TypedHirNode for HirForeignReadSize {
    type Outputs = Result<OutputPin<DtyImageSize>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let function = FunctionShader::of(
            graph,
            &self.function,
            &foreign_read_type(),
            ImageFilter::Hardware,
        )?;
        Ok(match function.sampled_image() {
            Some(image) => graph.add_node(HirImageSize::new(image)),
            None => self.render_size.require_producer()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::image::HirLoadImage;
    use crate::ir::{ForeignCode, ForeignImageRead, HirValueFunction};
    use crate::test_utils::{compile_blocking, image_function};
    use crate::wgsl_composer::CodeEnvironment;
    use runtime::operations::prelude::Operation;
    use slots::prelude::PathValue;
    use slots::{Encoding, InputKind, SlotId};

    const SHARP_DISK: &str =
        "fn main(position: vec2f) -> vec4f { return vec4f(step(length(position), 0.5)); }";
    const FILTERED_DISK: &str = "fn main(position: vec2f) -> vec4f { return vec4f(smoothstep(0.5 + footprint(), 0.5, length(position))); }";

    /// Foreign code lowered by naga: `shade`, a function of a GL uv reading each of `images`
    /// there through its read functions, at the levels each says.
    fn reading(images: &[(&str, ReadLevels)]) -> naga::Module {
        let stubs: String = (images.iter())
            .map(|(image, _)| shader_utils::image_read_stubs_glsl(image))
            .collect();
        let reads = (images.iter())
            .map(|(image, levels)| match levels {
                ReadLevels::Implicit => format!("_coollab_read_{image}(uv, 1.0)"),
                ReadLevels::Explicit => format!("_coollab_read_at_{image}(uv, vec2(0.25))"),
            })
            .collect::<Vec<_>>()
            .join(" + ");
        let glsl = format!(
            r"#version 450
layout(location = 0) out vec4 color;
{stubs}
vec4 shade(vec2 uv) {{ return {reads}; }}
void main() {{ color = shade(vec2(0.5)); }}"
        );
        let mut module = shader_utils::glsl_to_naga_module(
            &glsl,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .expect("test fixture should compile");
        module.entry_points.clear();
        module
    }

    /// The ValueFunction of foreign code reading each image of `reads` at its levels from what
    /// it is given, wired as the ISF importer wires it, in `graph`.
    fn foreign_function(
        graph: &mut HirGraph,
        reads: Vec<(&str, ReadLevels, OutputPin<TypedAtConstruction>)>,
    ) -> HirValueFunction {
        let size_type = ValueFunctionType {
            encoding: Encoding::Vector2,
            form: Form::Value,
        };
        let id = |name: String| SlotId::new(name).unwrap();
        let inputs = (reads.iter())
            .flat_map(|(image, _, _)| {
                [
                    (
                        id((*image).to_owned()),
                        foreign_read_type(),
                        InputKind::Ordinary,
                    ),
                    (
                        id(format!("{image}_size")),
                        size_type.clone(),
                        InputKind::Ordinary,
                    ),
                ]
            })
            .collect();
        let mut function = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return shade(position); }",
            "main",
            foreign_read_type(),
            inputs,
            CodeEnvironment::none(),
        )
        .unwrap();
        let levels: Vec<(&str, ReadLevels)> = (reads.iter())
            .map(|(image, levels, _)| (*image, *levels))
            .collect();
        let foreign_reads = (reads.iter())
            .map(|(image, levels, _)| ForeignImageRead {
                image: (*image).to_owned(),
                levels: *levels,
                filter: SamplerFilter::Linear,
                function: id((*image).to_owned()),
                size: id(format!("{image}_size")),
            })
            .collect();
        (function.set_foreign_code(ForeignCode::new(
            reading(&levels),
            0,
            "shade",
            foreign_reads,
        )))
        .unwrap();
        for (image, levels, wired) in reads {
            let read = match levels {
                ReadLevels::Implicit => wired.clone(),
                ReadLevels::Explicit => {
                    let mut filtered = HirFilteredAtLevels::new();
                    filtered.function.connect(wired.clone()).unwrap();
                    graph.add_node(filtered).into_output_pin()
                }
            };
            function.input_pin(image).unwrap().connect(read).unwrap();
            let mut size = HirForeignReadSize::new();
            size.function.connect(wired).unwrap();
            let size = graph.add_node(size);
            (function.input_pin(&format!("{image}_size")).unwrap())
                .connect(size.into_output_pin())
                .unwrap();
        }
        function
    }

    /// `function`, baked at the render size, codegened: its render passes and its mip chains.
    fn passes_and_mip_chains(mut graph: HirGraph, function: HirValueFunction) -> (usize, usize) {
        let function = graph.add_node(function).into_output_pin();
        let mut image = HirAsImage::at_render_size(DataType::COLOR_IMAGE).unwrap();
        image.image.connect(function).unwrap();
        let image = graph.add_node(image);
        graph.set_output(image);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        let operations = &executable.entry_function().code.operations;
        let count = |is: fn(&Operation) -> bool| operations.iter().filter(|op| is(op)).count();
        (
            count(|operation| matches!(operation, Operation::RenderPass(_))),
            count(|operation| matches!(operation, Operation::Mipmapped(_))),
        )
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

    /// Foreign code reading a function is one shader with it, no image between: unless it picks
    /// a coarser level than code ignoring its footprint can give, which is then baked with
    /// levels.
    #[test]
    fn foreign_code_composes_the_function_it_reads_and_bakes_it_only_for_its_levels() {
        for (wgsl, levels, expected) in [
            (SHARP_DISK, ReadLevels::Implicit, (1, 0)),
            (FILTERED_DISK, ReadLevels::Explicit, (1, 0)),
            (SHARP_DISK, ReadLevels::Explicit, (2, 1)),
        ] {
            let mut graph = HirGraph::new();
            let wired = disk(&mut graph, wgsl);
            let function = foreign_function(&mut graph, vec![("img", levels, wired)]);
            assert_eq!(
                passes_and_mip_chains(graph, function),
                expected,
                "{levels:?}"
            );
        }
    }

    /// An image wired in is sampled; read at the levels its reads pick, it has them.
    #[test]
    fn foreign_code_reads_an_image_at_the_levels_it_picks() {
        for (levels, mip_chains) in [(ReadLevels::Implicit, 0), (ReadLevels::Explicit, 1)] {
            let mut graph = HirGraph::new();
            let wired = image(&mut graph);
            let function = foreign_function(&mut graph, vec![("img", levels, wired)]);
            assert_eq!(passes_and_mip_chains(graph, function).1, mip_chains);
        }
    }

    /// Two reads' functions, each with what it captures, and the foreign code's own globals, in
    /// one shader: none collides.
    #[test]
    fn foreign_code_reads_two_functions_in_one_shader() {
        let mut graph = HirGraph::new();
        let a = disk(&mut graph, SHARP_DISK);
        let b = image(&mut graph);
        let function = foreign_function(
            &mut graph,
            vec![
                ("a", ReadLevels::Implicit, a),
                ("b", ReadLevels::Explicit, b),
            ],
        );
        assert_eq!(passes_and_mip_chains(graph, function), (1, 1));
    }

    /// A read picking no level picks it from its derivatives, which only a fragment stage has:
    /// a compute kernel reading the foreign code bakes it.
    #[test]
    fn foreign_code_reading_at_the_implicit_level_needs_the_fragment_stage() {
        let fragment_stage_uses = |levels| {
            let mut graph = HirGraph::new();
            let wired = disk(&mut graph, SHARP_DISK);
            let function = foreign_function(&mut graph, vec![("img", levels, wired)]);
            function.fragment_stage_uses().unwrap().len()
        };
        assert!(fragment_stage_uses(ReadLevels::Implicit) > 0);
        assert_eq!(fragment_stage_uses(ReadLevels::Explicit), 0);
    }
}
