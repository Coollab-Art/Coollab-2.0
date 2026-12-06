//! A foreign shader's reads of its image inputs made calls to functions of a position, so that
//! its host can give each input any function instead of a texture. Each read becomes a call to
//! one of four functions per input, declared as stubs ([`image_read_stubs_glsl`]) the host
//! replaces by the function it composes.

use crate::ast::{
    self, Host as _, HostMut as _, Visit, Visitor, VisitorMut, ast as glsl_ast, binary, float,
    function_name, int,
};
use crate::{InitializerScope, rewrite_unshadowed_variables};
use std::collections::HashMap;
use utils::{Result, ResultExt as _};

/// How [`rewrite_image_reads`] left the reads of one image input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageReads {
    /// Every read now calls the input's read functions. An input never read is rewritten too,
    /// with `ReadLevels::Implicit`.
    Rewritten { levels: ReadLevels },
    /// Every read left as it was, a texture: one of its uses is none the read functions express.
    KeptAsTexture { reason: String },
}

/// Which level of detail the reads of an input sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadLevels {
    /// Each read's footprint is the fragment's own.
    Implicit,
    /// Some read picks its level (a bias, `textureLod`, `textureGrad`, `texelFetch`,
    /// `textureQueryLevels`): the input must be mipmapped, or filter itself.
    Explicit,
}

/// One of the four functions each image input's reads are rewritten into calls of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageReadFunction {
    /// `vec4 (vec2 uv, float footprint_scale)`: the image at the GL normalized coordinate `uv`
    /// ((0, 0) bottom-left, as the shader wrote it), over a footprint the fragment's own times
    /// `footprint_scale`.
    Read,
    /// `vec4 (vec2 uv, vec2 footprint_uv)`: the image at `uv` over a footprint given per axis, in
    /// uv units.
    ReadAt,
    /// `ivec2 (int lod)`: the resolution of the image at level `lod`, its size `>> lod`, at least
    /// 1.
    Size,
    /// `int ()`: the number of mip levels of the image, as if mipmapped.
    Levels,
}

impl ImageReadFunction {
    pub const ALL: [Self; 4] = [Self::Read, Self::ReadAt, Self::Size, Self::Levels];

    /// Its name for the image `image`.
    pub fn name(self, image: &str) -> String {
        let function = match self {
            Self::Read => "read",
            Self::ReadAt => "read_at",
            Self::Size => "size",
            Self::Levels => "levels",
        };
        format!("_coollab_{function}_{image}")
    }

    /// Its declaration for the image `image`, a stub returning anything.
    fn stub_glsl(self, image: &str) -> String {
        let name = self.name(image);
        match self {
            Self::Read => {
                format!("vec4 {name}(vec2 uv, float footprint_scale) {{ return vec4(0.0); }}")
            }
            Self::ReadAt => {
                format!("vec4 {name}(vec2 uv, vec2 footprint_uv) {{ return vec4(0.0); }}")
            }
            Self::Size => format!("ivec2 {name}(int lod) {{ return ivec2(1); }}"),
            Self::Levels => format!("int {name}() {{ return 1; }}"),
        }
    }
}

/// The GLSL declaring the four read functions of the image `image` as stubs, to prepend to a
/// shader [`rewrite_image_reads`] rewrote.
pub fn image_read_stubs_glsl(image: &str) -> String {
    let stubs: Vec<String> = (ImageReadFunction::ALL.iter())
        .map(|function| function.stub_glsl(image))
        .collect();
    format!("\n{}\n", stubs.join("\n"))
}

/// Rewrites every read of each of `image_names` into calls to its read functions, as an
/// unshadowed name used as the sampler of a builtin read (`texture`, `textureLod`, `texelFetch`,
/// ...), in GL or Vulkan spelling. An input with a use those functions cannot express (passed to
/// a function of the shader, `textureGather`, assigned, ...) keeps all its reads untouched. Runs
/// before the Y-flip of the reads left as textures: the coordinates it passes on are as the
/// shader wrote them.
///
/// `texelFetch`'s level is pasted twice into its rewrite, so an expression with a side effect
/// there runs twice.
///
/// Returns how each of `image_names` was left, in their order.
pub fn rewrite_image_reads(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
    initializer_scope: InitializerScope,
) -> Result<Vec<ImageReads>> {
    if image_names.is_empty() {
        return Ok(Vec::new());
    }
    // Scope is resolved once, by marking each unshadowed use with a name of its own: the two
    // walks below then see only those, with no scope to track.
    let markers: HashMap<String, usize> = image_names
        .iter()
        .enumerate()
        .map(|(index, image)| (marker_name(image), index))
        .collect();
    rewrite_unshadowed_variables(translation_unit, initializer_scope, |name| {
        image_names
            .iter()
            .any(|image| image == name)
            .then(|| ast::variable(&marker_name(name)))
    });

    let mut classify = Classify {
        image_names,
        markers: &markers,
        usages: vec![Usage::default(); image_names.len()],
    };
    translation_unit.visit(&mut classify);
    let reads: Vec<ImageReads> = classify
        .usages
        .into_iter()
        .map(Usage::into_image_reads)
        .collect();

    let mut rewrite = Rewrite {
        image_names,
        markers: &markers,
        reads: &reads,
        needs_projected_uv_helper: false,
    };
    translation_unit.visit_mut(&mut rewrite);
    if rewrite.needs_projected_uv_helper {
        let helper = ast::parse(PROJECTED_UV_GLSL)
            .internal_context("parsing the built-in projective coordinate helper")?;
        translation_unit.0.splice(0..0, helper.0);
    }

    Ok(reads)
}

/// `textureProj`'s coordinate divided by its last component, whichever its size: the AST does
/// not know the type of an expression, GLSL's overloading does.
const PROJECTED_UV_FUNCTION: &str = "_coollab_projected_uv";
const PROJECTED_UV_GLSL: &str = r"
vec2 _coollab_projected_uv(vec3 coord) { return coord.xy / coord.z; }
vec2 _coollab_projected_uv(vec4 coord) { return coord.xy / coord.w; }
";

fn marker_name(image: &str) -> String {
    format!("_coollab_image_input_{image}")
}

fn marker_of(markers: &HashMap<String, usize>, expr: &glsl_ast::Expr) -> Option<usize> {
    let glsl_ast::ExprData::Variable(identifier) = &expr.content else {
        return None;
    };
    markers.get(identifier.content.0.as_str()).copied()
}

#[derive(Clone)]
struct Usage {
    levels: ReadLevels,
    /// Every use.
    uses: usize,
    /// The uses that are an argument of a call, which the call accounted for: a use it did not is
    /// in some other expression.
    call_arguments: usize,
    /// The first use the read functions cannot express.
    refusal: Option<String>,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            levels: ReadLevels::Implicit,
            uses: 0,
            call_arguments: 0,
            refusal: None,
        }
    }
}

impl Usage {
    fn refuse(&mut self, reason: String) {
        self.refusal.get_or_insert(reason);
    }

    fn into_image_reads(self) -> ImageReads {
        match self.refusal {
            Some(reason) => ImageReads::KeptAsTexture { reason },
            None if self.uses > self.call_arguments => ImageReads::KeptAsTexture {
                reason: "used as a value (assigned, indexed, in a ternary...), not read".to_owned(),
            },
            None => ImageReads::Rewritten {
                levels: self.levels,
            },
        }
    }
}

struct Classify<'a> {
    image_names: &'a [String],
    markers: &'a HashMap<String, usize>,
    usages: Vec<Usage>,
}

impl Visitor for Classify<'_> {
    fn visit_expr(&mut self, expr: &glsl_ast::Expr) -> Visit {
        match &expr.content {
            glsl_ast::ExprData::Variable(_) => {
                if let Some(image) = marker_of(self.markers, expr) {
                    self.usages[image].uses += 1;
                }
            }
            glsl_ast::ExprData::FunCall(fun_identifier, arguments) => {
                let function = function_name(fun_identifier);
                for (index, argument) in arguments.iter().enumerate() {
                    let Some(image) = marker_of(self.markers, argument) else {
                        continue;
                    };
                    let usage = &mut self.usages[image];
                    usage.call_arguments += 1;
                    let read = function.filter(|_| index == 0).and_then(|function| {
                        rewritten_read(function, &self.image_names[image], &arguments[1..])
                    });
                    match (read, function) {
                        (Some((_, ReadLevels::Explicit)), _) => {
                            usage.levels = ReadLevels::Explicit;
                        }
                        (Some((_, ReadLevels::Implicit)), _) => {}
                        (None, Some(function)) if is_builtin_read(function) => usage.refuse(
                            format!("read by `{function}` with arguments we cannot express"),
                        ),
                        (None, Some(function)) => {
                            usage.refuse(format!("passed to the function `{function}`"));
                        }
                        (None, None) => usage.refuse("passed to an array constructor".to_owned()),
                    }
                }
            }
            _ => {}
        }
        Visit::Children
    }
}

/// A builtin of GLSL reading a texture or querying one, rather than a function of the shader.
fn is_builtin_read(function: &str) -> bool {
    function.starts_with("texture") || function.starts_with("texel")
}

struct Rewrite<'a> {
    image_names: &'a [String],
    markers: &'a HashMap<String, usize>,
    reads: &'a [ImageReads],
    needs_projected_uv_helper: bool,
}

impl VisitorMut for Rewrite<'_> {
    fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
        let replacement = match &expr.content {
            glsl_ast::ExprData::FunCall(fun_identifier, arguments) => arguments
                .first()
                .and_then(|sampler| marker_of(self.markers, sampler))
                .filter(|image| matches!(self.reads[*image], ImageReads::Rewritten { .. }))
                .zip(function_name(fun_identifier))
                .and_then(|(image, function)| {
                    let (read, _) =
                        rewritten_read(function, &self.image_names[image], &arguments[1..])?;
                    self.needs_projected_uv_helper |= is_projective(function);
                    Some(read)
                }),
            // A use of an input kept as a texture, given its name back.
            glsl_ast::ExprData::Variable(_) => {
                marker_of(self.markers, expr).map(|image| ast::variable(&self.image_names[image]))
            }
            _ => None,
        };
        if let Some(replacement) = replacement {
            *expr = replacement;
        }
        // Descends into the replacement, which holds the read's arguments: a read nested in one
        // is rewritten too.
        Visit::Children
    }
}

fn is_projective(function: &str) -> bool {
    matches!(function, "textureProj" | "texture2DProj")
}

/// The call of the read functions of `image` that the builtin `function` reading it with
/// `arguments` (the sampler left out) becomes, and whether it picks its level; `None` for a
/// function, or a number of arguments, that has none.
fn rewritten_read(
    function: &str,
    image: &str,
    arguments: &[glsl_ast::Expr],
) -> Option<(glsl_ast::Expr, ReadLevels)> {
    use ReadLevels::{Explicit, Implicit};
    let read = |uv, footprint_scale| {
        ast::function_call(
            &ImageReadFunction::Read.name(image),
            vec![uv, footprint_scale],
        )
    };
    let read_at = |uv, footprint_uv| {
        ast::function_call(
            &ImageReadFunction::ReadAt.name(image),
            vec![uv, footprint_uv],
        )
    };
    let size = |lod| ast::function_call(&ImageReadFunction::Size.name(image), vec![lod]);
    // The size of a texel of the base level, in uv units, is 1 over this.
    let base_resolution = || ast::function_call("vec2", vec![size(int(0))]);
    let fetch = |texel: glsl_ast::Expr, lod: &glsl_ast::Expr| {
        let center = binary(
            glsl_ast::BinaryOpData::Add,
            ast::function_call("vec2", vec![texel]),
            float(0.5),
        );
        let uv = binary(
            glsl_ast::BinaryOpData::Div,
            center,
            ast::function_call("vec2", vec![size(lod.clone())]),
        );
        let level_scale =
            ast::function_call("exp2", vec![ast::function_call("float", vec![lod.clone()])]);
        read_at(
            uv,
            binary(glsl_ast::BinaryOpData::Div, level_scale, base_resolution()),
        )
    };
    let offset_uv = |uv: &glsl_ast::Expr, offset: &glsl_ast::Expr| {
        binary(
            glsl_ast::BinaryOpData::Add,
            uv.clone(),
            binary(
                glsl_ast::BinaryOpData::Div,
                ast::function_call("vec2", vec![offset.clone()]),
                base_resolution(),
            ),
        )
    };
    let exp2 = |exponent: &glsl_ast::Expr| ast::function_call("exp2", vec![exponent.clone()]);
    let projected =
        |coord: &glsl_ast::Expr| ast::function_call(PROJECTED_UV_FUNCTION, vec![coord.clone()]);

    Some(match (function, arguments) {
        ("texture" | "texture2D", [uv]) => (read(uv.clone(), float(1.0)), Implicit),
        ("texture" | "texture2D", [uv, bias]) => (read(uv.clone(), exp2(bias)), Explicit),
        ("textureLod" | "texture2DLod" | "texture2DLodEXT", [uv, lod]) => (
            read_at(
                uv.clone(),
                binary(glsl_ast::BinaryOpData::Div, exp2(lod), base_resolution()),
            ),
            Explicit,
        ),
        ("textureGrad" | "texture2DGradEXT", [uv, uv_per_x, uv_per_y]) => {
            let footprint = ast::function_call(
                "max",
                vec![
                    ast::function_call("length", vec![uv_per_x.clone()]),
                    ast::function_call("length", vec![uv_per_y.clone()]),
                ],
            );
            (
                read_at(uv.clone(), ast::function_call("vec2", vec![footprint])),
                Explicit,
            )
        }
        ("texelFetch", [texel, lod]) => (fetch(texel.clone(), lod), Explicit),
        ("texelFetchOffset", [texel, lod, offset]) => {
            let texel = binary(glsl_ast::BinaryOpData::Add, texel.clone(), offset.clone());
            (fetch(texel, lod), Explicit)
        }
        ("textureOffset", [uv, offset]) => (read(offset_uv(uv, offset), float(1.0)), Implicit),
        ("textureOffset", [uv, offset, bias]) => {
            (read(offset_uv(uv, offset), exp2(bias)), Explicit)
        }
        ("textureProj" | "texture2DProj", [coord]) => {
            (read(projected(coord), float(1.0)), Implicit)
        }
        ("textureProj" | "texture2DProj", [coord, bias]) => {
            (read(projected(coord), exp2(bias)), Explicit)
        }
        // Pixel coordinates.
        ("texture2DRect", [texel]) => (
            read(
                binary(
                    glsl_ast::BinaryOpData::Div,
                    texel.clone(),
                    base_resolution(),
                ),
                float(1.0),
            ),
            Implicit,
        ),
        ("textureSize", [lod]) => (size(lod.clone()), Implicit),
        ("textureQueryLevels", []) => (
            ast::function_call(&ImageReadFunction::Levels.name(image), Vec::new()),
            Explicit,
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite(code: &str, images: &[&str]) -> (String, Vec<ImageReads>) {
        let mut translation_unit = ast::parse(code).unwrap();
        let images: Vec<String> = images.iter().map(|image| (*image).to_owned()).collect();
        let reads = rewrite_image_reads(
            &mut translation_unit,
            &images,
            InitializerScope::IncludesDeclaredNames,
        )
        .unwrap();
        (ast::emit(&translation_unit), reads)
    }

    fn rewrite_body(body: &str) -> (String, ImageReads) {
        let (code, mut reads) = rewrite(&format!("void main() {{ {body} }}"), &["img"]);
        (code, reads.remove(0))
    }

    fn compact(code: &str) -> String {
        code.chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    }

    /// `template` with the names of `img`'s read functions in place of `{read}`, `{read_at}`,
    /// `{size}` and `{levels}`, and of `other`'s first in place of `{read_other}`.
    fn named(template: &str) -> String {
        let mut named = template.replace("{read_other}", &ImageReadFunction::Read.name("other"));
        for (placeholder, function) in [
            ("{read_at}", ImageReadFunction::ReadAt),
            ("{read}", ImageReadFunction::Read),
            ("{size}", ImageReadFunction::Size),
            ("{levels}", ImageReadFunction::Levels),
        ] {
            named = named.replace(placeholder, &function.name("img"));
        }
        named
    }

    /// Asserts `body`'s reads of `img` were rewritten, at `levels`, into code holding `expected`
    /// ([`named`], whitespace ignored), and that no read of `img` is left.
    fn assert_rewritten(body: &str, expected: &str, levels: ReadLevels) {
        let (code, reads) = rewrite_body(body);
        assert_eq!(reads, ImageReads::Rewritten { levels }, "{code}");
        assert!(
            compact(&code).contains(&compact(&named(expected))),
            "{code}"
        );
        assert!(!code.contains("(img"), "{code}");
        assert!(ast::parse(&code).is_ok(), "{code}");
    }

    fn assert_kept(body: &str) -> String {
        let (code, reads) = rewrite_body(body);
        assert!(
            matches!(reads, ImageReads::KeptAsTexture { .. }),
            "{reads:?} {code}"
        );
        assert!(!code.contains("_coollab"), "{code}");
        code
    }

    #[test]
    fn texture_reads_at_the_fragments_footprint() {
        assert_rewritten(
            "vec4 c = texture(img, uv);",
            "{read}(uv, 1.",
            ReadLevels::Implicit,
        );
        assert_rewritten(
            "vec4 c = texture2D(img, uv);",
            "{read}(uv, 1.",
            ReadLevels::Implicit,
        );
    }

    #[test]
    fn a_bias_scales_the_footprint() {
        assert_rewritten(
            "vec4 c = texture(img, uv, 2.0);",
            "{read}(uv, exp2(2.",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texture_lod_reads_at_an_absolute_footprint() {
        assert_rewritten(
            "vec4 c = textureLod(img, uv, 2.0);",
            "{read_at}(uv, exp2(2.) / vec2({size}(0)))",
            ReadLevels::Explicit,
        );
        assert_rewritten(
            "vec4 c = texture2DLodEXT(img, uv, 2.0);",
            "{read_at}(uv,",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texture_grad_reads_at_the_longest_gradient() {
        assert_rewritten(
            "vec4 c = textureGrad(img, uv, dx, dy);",
            "{read_at}(uv, vec2(max(length(dx), length(dy))))",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texel_fetch_reads_the_texel_center_at_its_level() {
        assert_rewritten(
            "vec4 c = texelFetch(img, p, 1);",
            "{read_at}((vec2(p) + 0.5) / vec2({size}(1)), exp2(float(1)) / vec2({size}(0)))",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texel_fetch_offset_fetches_the_offset_texel() {
        assert_rewritten(
            "vec4 c = texelFetchOffset(img, p, 0, ivec2(1, 0));",
            "vec2(p + ivec2(1, 0))",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texture_offset_shifts_by_base_texels() {
        assert_rewritten(
            "vec4 c = textureOffset(img, uv, ivec2(1, 0));",
            "{read}(uv + vec2(ivec2(1, 0)) / vec2({size}(0)), 1.",
            ReadLevels::Implicit,
        );
        assert_rewritten(
            "vec4 c = textureOffset(img, uv, ivec2(1, 0), 1.0);",
            "exp2(1.",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn texture_proj_divides_by_the_last_component() {
        let (code, _) = rewrite_body("vec4 c = textureProj(img, v);");
        assert!(
            compact(&code).contains(&named("{read}(_coollab_projected_uv(v),1.")),
            "{code}"
        );
        assert!(code.contains("vec2 _coollab_projected_uv(vec3"), "{code}");
    }

    #[test]
    fn texture_2d_rect_reads_pixel_coordinates() {
        assert_rewritten(
            "vec4 c = texture2DRect(img, p);",
            "{read}(p / vec2({size}(0)), 1.",
            ReadLevels::Implicit,
        );
    }

    #[test]
    fn queries_become_their_functions() {
        assert_rewritten(
            "ivec2 s = textureSize(img, 0);",
            "{size}(0)",
            ReadLevels::Implicit,
        );
        assert_rewritten(
            "int n = textureQueryLevels(img);",
            "{levels}()",
            ReadLevels::Explicit,
        );
    }

    #[test]
    fn a_read_nested_in_a_reads_argument_is_rewritten_too() {
        let (code, reads) = rewrite(
            "void main() { vec4 c = texture(img, texture(other, uv).xy); }",
            &["img", "other"],
        );
        assert!(
            reads
                .iter()
                .all(|reads| matches!(reads, ImageReads::Rewritten { .. })),
            "{reads:?}"
        );
        assert!(
            compact(&code).contains(&named("{read}({read_other}(uv,1.)")),
            "{code}"
        );
    }

    #[test]
    fn a_shadowed_name_is_left_alone() {
        let (code, reads) = rewrite_body("vec4 img = vec4(0.); vec4 c = texture(img, uv);");
        assert_eq!(
            reads,
            ImageReads::Rewritten {
                levels: ReadLevels::Implicit
            }
        );
        assert!(code.contains("texture(img, uv)"), "{code}");
        assert!(!code.contains("_coollab"), "{code}");
    }

    #[test]
    fn a_sampler_passed_to_a_function_keeps_every_read_a_texture() {
        let (code, mut reads) = rewrite(
            r"vec4 blur(sampler2D s) { return texture(s, vec2(0.)); }
              void main() { vec4 c = texture(img, uv) + blur(img); }",
            &["img"],
        );
        let reads = reads.remove(0);
        let ImageReads::KeptAsTexture { reason } = reads else {
            panic!("{reads:?}")
        };
        assert!(reason.contains("blur"), "{reason}");
        assert!(code.contains("texture(img, uv)"), "{code}");
        assert!(code.contains("blur(img)"), "{code}");
        assert!(!code.contains("_coollab"), "{code}");
    }

    #[test]
    fn texture_gather_keeps_every_read_a_texture() {
        let code = assert_kept("vec4 c = texture(img, uv) + textureGather(img, uv);");
        assert!(code.contains("texture(img, uv)"), "{code}");
    }

    #[test]
    fn a_use_as_a_value_keeps_every_read_a_texture() {
        assert_kept("vec4 c = texture(img, uv); sampler2D s = img;");
    }

    #[test]
    fn an_input_never_read_is_rewritten_with_no_reads() {
        let (_, reads) = rewrite_body("vec4 c = vec4(0.);");
        assert_eq!(
            reads,
            ImageReads::Rewritten {
                levels: ReadLevels::Implicit
            }
        );
    }

    /// The stubs and every rewritten form lower through naga's GLSL front end.
    #[test]
    fn the_stubs_and_the_rewritten_reads_lower_through_naga() {
        let (code, _) = rewrite(
            r"layout(location = 0) in vec2 uv;
              layout(location = 0) out vec4 color;
              void main() {
                  ivec2 p = ivec2(uv * 8.0);
                  color = texture(img, uv) + texture(img, uv, 1.0) + textureLod(img, uv, 2.0)
                      + textureGrad(img, uv, dFdx(uv), dFdy(uv)) + texelFetch(img, p, 0)
                      + texelFetchOffset(img, p, 1, ivec2(1, 0)) + textureOffset(img, uv, ivec2(1, 0))
                      + textureProj(img, vec3(uv, 1.0)) + textureProj(img, vec4(uv, 0.0, 1.0))
                      + vec4(vec2(textureSize(img, 0)), float(textureQueryLevels(img)), 0.0);
              }",
            &["img"],
        );
        let shader = format!("#version 450\n{}\n{code}", image_read_stubs_glsl("img"));
        if let Err(error) = crate::glsl_to_naga_module(
            &shader,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        ) {
            panic!("{error}");
        }
    }
}
