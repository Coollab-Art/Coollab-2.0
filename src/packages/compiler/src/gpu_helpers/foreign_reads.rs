//! How foreign code - an ISF's - reads an image through the read functions its reads were
//! rewritten into (`shader_utils::rewrite_image_reads`): three adapters per image calling what is
//! wired into it, each a part of the one composer the foreign code is a part or the entry of. See
//! `331-Foreign Code Composed as Functions.md`.

use super::function_shader::{
    FOOTPRINT_VARIABLE, ImageEdge, ImageFilter, ImageLevels, ImageReading, ImageSpanNames,
    TexelsFiltered, sampled_image_wired_into,
};
use crate::ir::*;
use crate::pin::*;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, WgslComposer};
use runtime::operations::prelude::*;
use shader_utils::{ImageReadFunction, foreign_read_encoding};
use slots::{Encoding, Form};
use utils::Result;

/// What a foreign shader reads of an image input: a colour in sRGB with straight alpha, an
/// overshoot kept, as its host uploads one (`shader_utils::foreign_image_accepts`).
pub fn foreign_read_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: foreign_read_encoding(),
        form: Form::IMAGE,
    }
}

/// The resolution a foreign shader reads an image over, in pixels ([`foreign_read_size`]).
pub fn foreign_read_size_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: Encoding::Vector2,
        form: Form::Value,
    }
}

/// How foreign code reads an image through its read functions, as its host samples a texture:
/// clamped to its edge texels, as it stores it, a colour where its alpha is 0 included; at the
/// levels its reader reads the code at, `inherited`, as any function reads the images it samples.
pub(crate) fn foreign_reading(inherited: ImageLevels) -> ImageReading {
    ImageReading {
        levels: inherited,
        edge: ImageEdge::Clamped,
        texels: TexelsFiltered::AsStored,
    }
}

/// The resolution foreign code reads what is wired into `pin` over - what `IMG_SIZE`,
/// `textureSize` and `texelFetch`'s grid read: an image's own, else the render size. Run as the
/// reader expands, before anything composes it.
pub(crate) fn foreign_read_size(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyImageSize>> {
    Ok(match sampled_image_wired_into(graph, pin)? {
        Some(image) => graph.add_node(HirImageSize::new(image)),
        None => graph.render_size(),
    })
}

/// An image sampled where foreign code reads it: the corners of the region of the scene it spans,
/// as WGSL expressions of the prelude.
pub(crate) struct SampledImage {
    region_min: String,
    region_max: String,
}

impl SampledImage {
    /// The image sampled from `texture`, its span the fields of `uniform_variable` its sampling
    /// filtered by `filter` reads (`ImageSpanNames`).
    pub(crate) fn of(texture: &str, uniform_variable: &str, filter: ImageFilter) -> Self {
        let span = ImageSpanNames::of(texture, filter);
        Self {
            region_min: format!("{uniform_variable}.{}", span.region_min),
            region_max: format!("{uniform_variable}.{}", span.region_max),
        }
    }
}

/// What the read functions of one image call: what is wired into it, a function of a 2D position,
/// a function returning the resolution it is read over, and the image it samples where it is one.
pub(crate) struct ReadAdapters {
    pub(crate) root: PartFunction,
    pub(crate) size: PartFunction,
    pub(crate) sampled: Option<SampledImage>,
}

/// `foreign`'s module added to `composer` as a part, each of its reads' functions implemented
/// over what `adapters_of` gives it ([`add_read_functions`]): its function, which the
/// ValueFunction's WGSL calls.
pub(crate) fn add_foreign_module_part(
    composer: &mut WgslComposer,
    foreign: &ForeignCode,
    mut adapters_of: impl FnMut(&mut WgslComposer, &ForeignRead) -> Result<ReadAdapters>,
) -> Result<PartItem> {
    let mut bound = Vec::new();
    for read in foreign.reads() {
        let adapters = adapters_of(composer, read)?;
        bound.extend(add_read_functions(composer, &read.read, adapters)?);
    }
    composer
        .add_module_part(foreign.module(), &bound)?
        .bindable_item(foreign.function())
}

/// The name the read functions of an image call what is wired into it by.
const ROOT: &str = "root";
/// The name they call its resolution by, in pixels.
const SIZE: &str = "size";

/// Adds to `composer` the three functions implementing the read functions of an image `read`
/// reads (`shader_utils::image_read_stubs_glsl`), each under the stub's name for it, by calling
/// what is wired into it - its `adapters`' root - at the point of its frame a GL normalized
/// coordinate (`(0, 0)` bottom-left) reads, over the frame of the resolution its size returns: an
/// image's own, the render size for code. An image sampled is read over the region it spans,
/// clamped to its edge texels, as a foreign host samples one; code is read over the frame, past
/// its edge. Read through `read`'s filter: `Nearest` reads each texel of its size whole. The
/// prelude declares [`FOOTPRINT_VARIABLE`] and the frame's functions. Returns the items binding
/// the stubs.
pub(crate) fn add_read_functions(
    composer: &mut WgslComposer,
    read: &ForeignImageRead,
    adapters: ReadAdapters,
) -> Result<Vec<(String, PartItem)>> {
    let part = composer.add_part(
        &read_functions_wgsl(adapters.sampled.as_ref(), read.filter),
        &[
            (ROOT.to_owned(), adapters.root.into()),
            (SIZE.to_owned(), adapters.size.into()),
        ],
        &CodeEnvironment::none(),
    )?;
    (ImageReadFunction::ALL.iter())
        .map(|function| {
            let implementation = part.bindable_item(adapter_name(*function))?;
            Ok((function.name(&read.image), implementation))
        })
        .collect()
}

/// The function of [`read_functions_wgsl`] implementing `function`.
fn adapter_name(function: ImageReadFunction) -> &'static str {
    match function {
        ImageReadFunction::Read => "foreign_read",
        ImageReadFunction::ReadAt => "foreign_read_at",
        ImageReadFunction::Size => "foreign_size",
    }
}

/// The three functions of [`add_read_functions`], calling [`ROOT`] and [`SIZE`].
fn read_functions_wgsl(sampled: Option<&SampledImage>, filter: SamplerFilter) -> String {
    // Where a uv reads, before its filter snaps it; and what it spans in the scene.
    let (uv, position, extent) = match sampled {
        Some(SampledImage {
            region_min: min,
            region_max: max,
        }) => (
            "clamp(uv, 0.5 / size, 1.0 - 0.5 / size)",
            format!("scene_from_uv_in_region(vec2f(read_uv.x, 1.0 - read_uv.y), {min}, {max})"),
            format!("abs({max} - {min})"),
        ),
        None => (
            "uv",
            "scene_from_gl_uv(read_uv, size)".to_owned(),
            "size / pixels_per_scene_unit(size)".to_owned(),
        ),
    };
    let read_uv = match filter {
        SamplerFilter::Linear => uv.to_owned(),
        // The centre of the texel it falls in.
        SamplerFilter::Nearest => format!("(floor({uv} * size) + 0.5) / size"),
    };
    format!(
        r"
fn foreign_read_at(uv: vec2f, footprint_uv: vec2f) -> vec4f {{
    let size = {SIZE}();
    {FOOTPRINT_VARIABLE} = footprint_uv * {extent};
    let read_uv = {read_uv};
    return {ROOT}({position});
}}

fn foreign_read(uv: vec2f) -> vec4f {{
    // As a GPU picks a footprint: by how much the uv changes between neighbouring fragments.
    return foreign_read_at(uv, max(abs(dpdx(uv)), abs(dpdy(uv))));
}}

fn foreign_size(level: i32) -> vec2<i32> {{
    return max(vec2<i32>({SIZE}()) >> vec2<u32>(u32(max(level, 0))), vec2<i32>(1));
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::test_utils::{FILTERED_DISK, SHARP_DISK, compile_blocking, disk, loaded_image};
    use runtime::operations::prelude::Operation;

    /// Foreign code lowered by naga: `shade`, a function of a GL uv reading each of `images`
    /// there through the read function each says: `Read`, over the fragment's footprint, or
    /// `ReadAt`, over one it gives.
    fn reading(images: &[(&str, ImageReadFunction)]) -> naga::Module {
        let stubs: String = (images.iter())
            .map(|(image, _)| shader_utils::image_read_stubs_glsl(image))
            .collect();
        let reads = (images.iter())
            .map(|(image, function)| match function {
                ImageReadFunction::ReadAt => format!("{}(uv, vec2(0.25))", function.name(image)),
                _ => format!("{}(uv)", ImageReadFunction::Read.name(image)),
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

    /// The ValueFunction of foreign code reading each image of `reads` through its read function
    /// from what it is given.
    fn foreign_function(
        reads: Vec<(&str, ImageReadFunction, OutputPin<TypedAtConstruction>)>,
    ) -> HirValueFunction {
        let mut function = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return shade(position); }",
            "main",
            foreign_read_type(),
            Vec::new(),
            crate::wgsl_composer::CodeEnvironment::none(),
        )
        .unwrap();
        let calls: Vec<(&str, ImageReadFunction)> = (reads.iter())
            .map(|(image, function, _)| (*image, *function))
            .collect();
        let foreign_reads = (reads.into_iter())
            .map(|(image, _, wired)| {
                let read = ForeignImageRead {
                    image: image.to_owned(),
                    filter: SamplerFilter::Linear,
                };
                (read, wired)
            })
            .collect();
        (function.set_foreign_code(reading(&calls), "shade", foreign_reads)).unwrap();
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

    /// Foreign code reading a function is one shader with it, no image between, whatever
    /// footprint it reads over, and an image wired in gets no levels: a foreign host has no
    /// mipmaps.
    #[test]
    fn foreign_code_composes_what_it_reads_and_builds_no_levels() {
        for function in [ImageReadFunction::Read, ImageReadFunction::ReadAt] {
            for wgsl in [SHARP_DISK, FILTERED_DISK] {
                let mut graph = HirGraph::new();
                let wired = disk(&mut graph, wgsl);
                let foreign = foreign_function(vec![("img", function, wired)]);
                assert_eq!(
                    passes_and_mip_chains(graph, foreign),
                    (1, 0),
                    "{function:?}"
                );
            }
            let mut graph = HirGraph::new();
            let wired = loaded_image(&mut graph);
            let foreign = foreign_function(vec![("img", function, wired)]);
            assert_eq!(
                passes_and_mip_chains(graph, foreign),
                (1, 0),
                "{function:?}"
            );
        }
    }

    /// Two reads' functions, each with what it captures, and the foreign code's own globals, in
    /// one shader: none collides.
    #[test]
    fn foreign_code_reads_two_functions_in_one_shader() {
        let mut graph = HirGraph::new();
        let a = disk(&mut graph, SHARP_DISK);
        let b = loaded_image(&mut graph);
        let function = foreign_function(vec![
            ("a", ImageReadFunction::Read, a),
            ("b", ImageReadFunction::ReadAt, b),
        ]);
        assert_eq!(passes_and_mip_chains(graph, function), (1, 0));
    }

    /// A read over the fragment's footprint takes it from its derivatives, which only a fragment
    /// stage has: a compute kernel reading the foreign code bakes it.
    #[test]
    fn foreign_code_reading_at_the_fragments_footprint_needs_the_fragment_stage() {
        let fragment_stage_uses = |function| {
            let mut graph = HirGraph::new();
            let wired = disk(&mut graph, SHARP_DISK);
            let foreign = foreign_function(vec![("img", function, wired)]);
            foreign.fragment_stage_uses().unwrap().len()
        };
        assert!(fragment_stage_uses(ImageReadFunction::Read) > 0);
        assert_eq!(fragment_stage_uses(ImageReadFunction::ReadAt), 0);
    }
}
