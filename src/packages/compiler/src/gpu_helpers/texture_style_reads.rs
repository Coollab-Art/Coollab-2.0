//! A function read as a texture is: code lowered by naga - an ISF's - reads an image through the
//! read functions its reads were rewritten into (`shader_utils::rewrite_image_reads`), three
//! adapters per image calling what is wired into it, each a part of the one composer the code is
//! a part or the entry of, by the texture convention its format declares
//! (`shader_utils::TextureConvention`). See `331-Foreign Code Composed as Functions.md`.

use super::function_shader::{
    FOOTPRINT_VARIABLE, ImageFilter, ImageSpanNames, sampled_image_wired_into,
};
use crate::ir::*;
use crate::pin::*;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, WgslComposer};
use runtime::operations::prelude::*;
use shader_utils::{ImageReadFunction, TextureConvention, TextureEdge, UvOrigin};
use slots::{Encoding, Form};
use utils::Result;

/// The resolution code reads an image over as a texture, in pixels ([`texture_style_read_size`]).
pub fn texture_style_read_size_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: Encoding::Vector2.into(),
        form: Form::Value,
    }
}

/// The resolution code reads what is wired into `pin` over as a texture - what `IMG_SIZE`,
/// `textureSize` and `texelFetch`'s grid read: an image's own, else the render size. Run as the
/// reader expands, before anything composes it.
pub(crate) fn texture_style_read_size(
    graph: &mut IrGraph,
    pin: &InputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyImageSize>> {
    Ok(match sampled_image_wired_into(graph, pin)? {
        Some(image) => graph.add_node(HirImageSize::new(image)),
        None => graph.render_size(),
    })
}

/// The region of the scene an image sampled where code reads it as a texture spans: its corners, as
/// WGSL expressions of the prelude.
pub(crate) struct SampledRegion {
    region_min: String,
    region_max: String,
}

impl SampledRegion {
    /// The region of the image sampled from `texture`: the fields of `uniform_variable` its
    /// sampling filtered by `filter` reads (`ImageSpanNames`).
    pub(crate) fn of(texture: &str, uniform_variable: &str, filter: ImageFilter) -> Self {
        let span = ImageSpanNames::of(texture, filter);
        Self {
            region_min: format!("{uniform_variable}.{}", span.region_min),
            region_max: format!("{uniform_variable}.{}", span.region_max),
        }
    }
}

/// What the read functions of one image call: what is wired into it, a function of a 2D position,
/// a function returning the resolution it is read over, and the region the image it samples
/// spans, where it is one.
pub(crate) struct ReadAdapters {
    pub(crate) root: PartFunction,
    pub(crate) size: PartFunction,
    pub(crate) sampled_region: Option<SampledRegion>,
}

/// `code`'s module added to `composer` as a part, each of its reads' functions implemented
/// over what `adapters_of` gives it ([`add_read_functions`]): its function, which the
/// ValueFunction's WGSL calls.
pub(crate) fn add_texture_reading_part(
    composer: &mut WgslComposer,
    code: &TextureReadingCode,
    mut adapters_of: impl FnMut(&mut WgslComposer, &TextureStyleReadInputs) -> Result<ReadAdapters>,
) -> Result<PartItem> {
    let mut bound = Vec::new();
    for read in code.reads() {
        let adapters = adapters_of(composer, read)?;
        bound.extend(add_read_functions(composer, &read.read, adapters)?);
    }
    composer
        .add_module_part(code.module(), &bound)?
        .bindable_item(code.function())
}

/// The name the read functions of an image call what is wired into it by.
const ROOT: &str = "root";
/// The name they call its resolution by, in pixels.
const SIZE: &str = "size";

/// Adds to `composer` the three functions implementing the read functions of an image `read`
/// reads (`shader_utils::image_read_stubs_glsl`), each under the stub's name for it, by calling
/// what is wired into it - its `adapters`' root - at the point of its frame a normalized
/// coordinate of `read`'s convention reads, over the frame of the resolution its size returns: an
/// image's own, the render size for code. An image sampled is read over the region it spans, past
/// its edge as the convention says; code is read over the frame, past its edge. Read through
/// `read`'s filter: `Nearest` reads each texel of its size whole. The prelude declares
/// [`FOOTPRINT_VARIABLE`] and the frame's functions. Returns the items binding the stubs.
pub(crate) fn add_read_functions(
    composer: &mut WgslComposer,
    read: &TextureStyleRead,
    adapters: ReadAdapters,
) -> Result<Vec<(String, PartItem)>> {
    let part = composer.add_part(
        &read_functions_wgsl(adapters.sampled_region.as_ref(), read),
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
        ImageReadFunction::Read => "texture_read",
        ImageReadFunction::ReadAt => "texture_read_at",
        ImageReadFunction::Size => "texture_size",
    }
}

/// The three functions of [`add_read_functions`], calling [`ROOT`] and [`SIZE`].
fn read_functions_wgsl(sampled_region: Option<&SampledRegion>, read: &TextureStyleRead) -> String {
    let TextureConvention {
        uv_origin, edge, ..
    } = read.convention;
    // Where a uv reads, before its filter snaps it.
    let uv = match (sampled_region, edge) {
        (Some(_), TextureEdge::ClampToEdgeTexel) => "clamp(uv, 0.5 / size, 1.0 - 0.5 / size)",
        (None, _) => "uv",
    };
    let read_uv = match read.filter {
        SamplerFilter::Linear => uv.to_owned(),
        // The centre of the texel it falls in.
        SamplerFilter::Nearest => format!("(floor({uv} * size) + 0.5) / size"),
    };
    // The texture uv it reads, `(0, 0)` top-left.
    let texture_uv = match uv_origin {
        UvOrigin::BottomLeft => "vec2f(read_uv.x, 1.0 - read_uv.y)",
        UvOrigin::TopLeft => "read_uv",
    };
    // Where it reads in the scene, and what it spans there.
    let (position, extent) = match sampled_region {
        Some(SampledRegion {
            region_min: min,
            region_max: max,
        }) => (
            format!("scene_from_uv_in_region({texture_uv}, {min}, {max})"),
            format!("abs({max} - {min})"),
        ),
        None => (
            format!("scene_from_uv({texture_uv}, size)"),
            "size / pixels_per_scene_unit(size)".to_owned(),
        ),
    };
    format!(
        r"
fn texture_read_at(uv: vec2f, footprint_uv: vec2f) -> vec4f {{
    let size = {SIZE}();
    {FOOTPRINT_VARIABLE} = footprint_uv * {extent};
    let read_uv = {read_uv};
    return {ROOT}({position});
}}

fn texture_read(uv: vec2f) -> vec4f {{
    // As a GPU picks a footprint: by how much the uv changes between neighbouring fragments.
    return texture_read_at(uv, max(abs(dpdx(uv)), abs(dpdy(uv))));
}}

fn texture_size() -> vec2<i32> {{
    return vec2<i32>({SIZE}());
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
    use shader_utils::{GL_SHADER_COLOR, GL_TEXTURE_CONVENTION};

    /// Code lowered by naga from GLSL: `shade`, a function of a GL uv reading each of `images`
    /// there through the read function each says: `Read`, over the fragment's footprint, or
    /// `ReadAt`, over one it gives.
    fn reading(images: &[(&str, ImageReadFunction)]) -> naga::Module {
        let stubs: String = (images.iter())
            .map(|(image, _)| shader_utils::image_read_stubs_glsl(image))
            .collect();
        let reads = (images.iter())
            .map(|(image, function)| match function {
                ImageReadFunction::Read => format!("{}(uv)", function.name(image)),
                ImageReadFunction::ReadAt => format!("{}(uv, vec2(0.25))", function.name(image)),
                ImageReadFunction::Size => panic!("`Size` reads no image"),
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

    /// The ValueFunction of lowered code reading each image of `reads` through its read function
    /// from what it is given.
    fn texture_reading_function(
        reads: Vec<(&str, ImageReadFunction, OutputPin<TypedAtConstruction>)>,
    ) -> HirValueFunction {
        let mut function = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return shade(position); }",
            "main",
            ValueFunctionType {
                encoding: GL_SHADER_COLOR.into(),
                form: Form::IMAGE,
            },
            Vec::new(),
            crate::wgsl_composer::CodeEnvironment::none(),
        )
        .unwrap();
        let calls: Vec<(&str, ImageReadFunction)> = (reads.iter())
            .map(|(image, function, _)| (*image, *function))
            .collect();
        let texture_style_reads = (reads.into_iter())
            .map(|(image, _, wired)| {
                let read = TextureStyleRead {
                    image: image.to_owned(),
                    filter: SamplerFilter::Linear,
                    convention: GL_TEXTURE_CONVENTION,
                };
                (read, wired)
            })
            .collect();
        (function.set_texture_reading_code(reading(&calls), "shade", texture_style_reads)).unwrap();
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

    /// Code reading a function as a texture is one shader with it, no image between, whatever
    /// footprint it reads over, and an image wired in gets no levels: a texture is read
    /// at its base level.
    #[test]
    fn code_reading_a_texture_composes_what_it_reads_and_builds_no_levels() {
        for read_function in [ImageReadFunction::Read, ImageReadFunction::ReadAt] {
            for wgsl in [SHARP_DISK, FILTERED_DISK] {
                let mut graph = HirGraph::new();
                let wired = disk(&mut graph, wgsl);
                let function = texture_reading_function(vec![("img", read_function, wired)]);
                assert_eq!(
                    passes_and_mip_chains(graph, function),
                    (1, 0),
                    "{read_function:?}"
                );
            }
            let mut graph = HirGraph::new();
            let wired = loaded_image(&mut graph);
            let function = texture_reading_function(vec![("img", read_function, wired)]);
            assert_eq!(
                passes_and_mip_chains(graph, function),
                (1, 0),
                "{read_function:?}"
            );
        }
    }

    /// Two reads' functions, each with what it captures, and the lowered code's own globals, in
    /// one shader: none collides.
    #[test]
    fn code_reads_two_functions_in_one_shader() {
        let mut graph = HirGraph::new();
        let a = disk(&mut graph, SHARP_DISK);
        let b = loaded_image(&mut graph);
        let function = texture_reading_function(vec![
            ("a", ImageReadFunction::Read, a),
            ("b", ImageReadFunction::ReadAt, b),
        ]);
        assert_eq!(passes_and_mip_chains(graph, function), (1, 0));
    }

    /// A read over the fragment's footprint takes it from its derivatives, which only a fragment
    /// stage has: a compute kernel reading the code bakes it.
    #[test]
    fn code_reading_at_the_fragments_footprint_needs_the_fragment_stage() {
        let fragment_stage_uses = |read_function| {
            let mut graph = HirGraph::new();
            let wired = disk(&mut graph, SHARP_DISK);
            let function = texture_reading_function(vec![("img", read_function, wired)]);
            function.fragment_stage_uses().unwrap().len()
        };
        assert!(fragment_stage_uses(ImageReadFunction::Read) > 0);
        assert_eq!(fragment_stage_uses(ImageReadFunction::ReadAt), 0);
    }
}
