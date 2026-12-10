//! Opt-in compatibility fixes for imported GLSL (ISF) - shaders authored in another tool's
//! conventions, not as Coollab's own shaders. Coollab-authored GLSL must NOT route through
//! `apply_imported_glsl_fixes`: we can fix the strict naga errors at dev time.

use crate::ast::{self, HostMut as _, Visit, VisitorMut, ast as glsl_ast};
use crate::ast_helpers::is_varying_storage;
use crate::image_reads::is_builtin_read;
use std::collections::HashSet;
use utils::{Error, Result, ResultExt as _, internal_error, unsupported_error};

/// Applies every fix to an already-parsed AST: OpenGL spellings made Vulkan's
/// ([`opengl_to_vulkan`]), varyings given locations from `first_varying_location` on - a host
/// reserves the ones below for its own ([`rewrite_varyings`]) -, the uniforms it never feeds
/// zeroed ([`strip_unknown_uniforms`]), and OpenGL's bottom-left Y origin flipped ([`flip_y`]).
/// Errors only on a `stage` with no varyings (a compute shader).
pub fn apply_imported_glsl_fixes(
    translation_unit: &mut ast::TranslationUnit,
    stage: naga::ShaderStage,
    first_varying_location: u32,
) -> Result<()> {
    opengl_to_vulkan(translation_unit, stage);
    rewrite_varyings(translation_unit, stage, first_varying_location)?;
    strip_unknown_uniforms(translation_unit);
    // Must run after the texture2D->texture rename (flip_y only matches `texture`).
    flip_y(translation_unit)?;
    Ok(())
}

/// Rename OpenGL GLSL spellings to their Vulkan equivalents (`texture2D` -> `texture`, etc.).
///
/// Does NOT translate `texture2DRect`: rectangle textures (pixel-coordinate sampling) have
/// no Vulkan equivalent, so there's no spelling to rename them to - a caller that supports
/// them (e.g. ISF) must handle them itself.
fn opengl_to_vulkan(translation_unit: &mut ast::TranslationUnit, stage: naga::ShaderStage) {
    // texture2DRect intentionally not renamed (see doc).
    let mut renames = vec![("texture2D", "texture")];
    if stage == naga::ShaderStage::Vertex {
        renames.push(("gl_VertexID", "gl_VertexIndex"));
        renames.push(("gl_InstanceID", "gl_InstanceIndex"));
    }
    ast::rename_identifiers(translation_unit, &renames);
}

// Swap the legacy `varying` storage qualifier to `in` (fragment) / `out` (vertex), and
/// give each varying an explicit `layout(location = N)` (Vulkan requires it). Matrix
/// varyings consume one location per column; arrays multiply by their length.
/// Declarations that already carry a `layout(location ...)` are left untouched.
///
/// Errors for any non-vertex/fragment `stage` (compute, mesh, ray-tracing, ...): those
/// have no in/out varyings, so the direction is undefined.
fn rewrite_varyings(
    translation_unit: &mut ast::TranslationUnit,
    stage: naga::ShaderStage,
    start_location: u32,
) -> Result<()> {
    let direction = match stage {
        naga::ShaderStage::Fragment => glsl_ast::StorageQualifierData::In,
        naga::ShaderStage::Vertex => glsl_ast::StorageQualifierData::Out,
        stage => {
            return Err(internal_error!(
                "varyings only apply to vertex/fragment shaders, not to {stage:?}"
            ));
        }
    };

    struct RewriteVaryings {
        direction: glsl_ast::StorageQualifierData,
        next_location: u32,
    }
    impl VisitorMut for RewriteVaryings {
        fn visit_declaration(&mut self, declaration: &mut glsl_ast::Declaration) -> Visit {
            let glsl_ast::DeclarationData::InitDeclaratorList(list) = &mut declaration.content
            else {
                return Visit::Children;
            };
            // TODO(GLSL): one declarator only. `varying vec2 a, b;` is two varyings needing two
            // locations, but the qualifier they share can only carry one, so both would land on
            // the same location and `next_location` would drift. Fixing it means splitting the
            // declaration into one per name. Untouched for now because naga rejects a shared
            // location loudly rather than mis-rendering, and no source we import declares
            // varyings that way. (Reading the qualifier off `head` is *correct*, though: in GLSL
            // it belongs to the declaration, and `SingleDeclarationNoType` has no type at all.)
            let single = &mut list.content.head.content;
            let Some(qualifier) = &single.ty.content.qualifier else {
                return Visit::Children;
            };

            // Decide whether to rewrite using only immutable reads first.
            let already_located = qualifier.content.qualifiers.iter().any(|spec| {
                matches!(&spec.content, glsl_ast::TypeQualifierSpecData::Layout(layout)
                    if layout.content.ids.iter().any(|id| matches!(&id.content,
                        glsl_ast::LayoutQualifierSpecData::Identifier(name, _)
                            if name.content.0.as_str() == "location")))
            });
            let storage_index = qualifier
                .content
                .qualifiers
                .iter()
                .position(|spec| is_varying_storage(&spec.content));
            let (Some(storage_index), false) = (storage_index, already_located) else {
                return Visit::Children;
            };
            let location = self.next_location;
            self.next_location += varying_location_count(single);

            // Now take the mutable borrow to apply the rewrite.
            let Some(qualifier) = &mut single.ty.content.qualifier else {
                return Visit::Children;
            };
            // varying -> in/out for this stage (modern `in`/`out` are left as-is).
            if let glsl_ast::TypeQualifierSpecData::Storage(storage) =
                &mut qualifier.content.qualifiers[storage_index].content
                && matches!(storage.content, glsl_ast::StorageQualifierData::Varying)
            {
                storage.content = self.direction.clone();
            }

            // Prepend `layout(location = N)`.
            let location_spec = glsl_ast::LayoutQualifierSpecData::Identifier(
                glsl_ast::IdentifierData("location".into()).into(),
                Some(Box::new(ast::int(location as i32))),
            )
            .into();
            let layout = glsl_ast::TypeQualifierSpecData::Layout(
                glsl_ast::LayoutQualifierData {
                    ids: vec![location_spec],
                }
                .into(),
            )
            .into();
            qualifier.content.qualifiers.insert(0, layout);

            Visit::Children
        }
    }

    /// Locations consumed by a varying: matrix columns (1 for non-matrix) times the
    /// array length (1 if not an array).
    fn varying_location_count(single: &glsl_ast::SingleDeclarationData) -> u32 {
        use glsl_ast::TypeSpecifierNonArrayData as Ty;
        let columns = match &single.ty.content.ty.content.ty.content {
            Ty::Mat2 | Ty::Mat22 | Ty::Mat23 | Ty::Mat24 => 2,
            Ty::Mat3 | Ty::Mat32 | Ty::Mat33 | Ty::Mat34 => 3,
            Ty::Mat4 | Ty::Mat42 | Ty::Mat43 | Ty::Mat44 => 4,
            _ => 1,
        };
        let array_length: u32 = single
            .array_specifier
            .as_ref()
            .map(|spec| {
                spec.content
                    .dimensions
                    .iter()
                    .map(|dimension| match &dimension.content {
                        glsl_ast::ArraySpecifierDimensionData::ExplicitlySized(expr) => {
                            match &expr.content {
                                glsl_ast::ExprData::IntConst(n) if *n > 0 => *n as u32,
                                glsl_ast::ExprData::UIntConst(n) if *n > 0 => *n,
                                _ => 1,
                            }
                        }
                        glsl_ast::ArraySpecifierDimensionData::Unsized => 1,
                    })
                    .product()
            })
            .unwrap_or(1);
        columns * array_length
    }

    let mut visitor = RewriteVaryings {
        direction,
        next_location: start_location,
    };
    translation_unit.visit_mut(&mut visitor);
    Ok(())
}

/// Neutralize uniforms the host doesn't provide - ones the source declares but that the
/// host never feeds - by turning them into zero-initialized globals. Only correct when the
/// host ignores such uniforms (ISF); a source that feeds its own uniforms must
/// NOT run this. See `39-Bare Uniform Stripping.md`, `79-GLSL AST.md`.
fn strip_unknown_uniforms(translation_unit: &mut ast::TranslationUnit) {
    struct StripUniform;
    impl VisitorMut for StripUniform {
        fn visit_declaration(&mut self, declaration: &mut glsl_ast::Declaration) -> Visit {
            // TODO(GLSL): Only plain declarations. Known gap: an unknown uniform *block*
            // (`uniform Name { ... };`, a separate `DeclarationData::Block` node) is left
            // untouched, so it would still need a binding. We don't neutralize it because
            // (1) it would mean converting the block's members into globals, not just
            // dropping a qualifier, and (2) ISF sources don't declare their own
            // blocks - and if one ever did, naga errors loudly rather than mis-rendering.
            if let glsl_ast::DeclarationData::InitDeclaratorList(list) = &mut declaration.content {
                let specified_type = &mut list.content.head.content.ty.content;
                let is_uniform = specified_type.qualifier.as_ref().is_some_and(|qualifier| {
                    qualifier.content.qualifiers.iter().any(|spec| {
                        matches!(&spec.content, glsl_ast::TypeQualifierSpecData::Storage(storage)
                            if matches!(storage.content, glsl_ast::StorageQualifierData::Uniform))
                    })
                });
                if is_uniform {
                    // Drop the WHOLE qualifier, not just `uniform`: a leftover
                    // `layout(location = N)` on a plain global is rejected by naga and
                    // would collide with the locations we assign varyings.
                    specified_type.qualifier = None;
                }
            }
            Visit::Children
        }
    }
    translation_unit.visit_mut(&mut StripUniform);
}

/// Flips every builtin read of a texture by a source using OpenGL's bottom-left Y origin into the
/// texture's top-left one: a normalized coordinate's `y` becomes `1 - y` (a projective one's
/// `w - y`), a texel's `height - 1 - y`, an offset's and a gradient's `y` its opposite, and the
/// four texels a gather returns, clockwise from the upper left in GL (j up), reordered from the
/// flipped rows. Run after `opengl_to_vulkan` (which renames `texture2D` -> `texture`, the only
/// spelling this matches) and after `rewrite_image_reads`, whose read functions flip by the
/// convention of each read: only the reads left reading a texture remain. Extra arguments (a bias,
/// a level, a gather's component) are kept. Errs on a builtin read it knows no flip of, which
/// would otherwise read upside down.
///
/// IMPORTANT: this does NOT flip `texture2DRect`. Its coords are in pixels of a size it cannot
/// query, so pixel-coordinate sampling must be Y-flipped by the caller (in ISF, by the per-image
/// pixel helper).
///
/// See `41-Sampler Alias and Inline Y-Flip.md`, `18-ISF Y-Flip Fix for Ping-Pong Textures.md` and
/// `343-ISF Captured Textures.md`.
fn flip_y(translation_unit: &mut ast::TranslationUnit) -> Result<()> {
    struct FlipY {
        wrapped_any: bool,
        /// The functions the shader defines, which no builtin read is, whatever their name.
        defined: HashSet<String>,
        /// The first error met while visiting, which a visitor cannot return.
        error: Option<Error>,
    }
    impl VisitorMut for FlipY {
        fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
            let glsl_ast::ExprData::FunCall(fun_identifier, arguments) = &mut expr.content else {
                return Visit::Children;
            };
            let Some(function) = ast::function_name(fun_identifier) else {
                return Visit::Children;
            };
            if self.defined.contains(function) {
                return Visit::Children;
            }
            // Exact match: `texture2DRect` and friends are intentionally excluded (see doc).
            let read = match FlippedRead::of(function) {
                Ok(Some(read)) => read,
                Ok(None) => return Visit::Children,
                Err(error) => {
                    self.error.get_or_insert(error);
                    return Visit::Children;
                }
            };
            if arguments.len() < 2 {
                return Visit::Children;
            }
            let wrap = |argument: &mut glsl_ast::Expr, helper: &str| {
                *argument = ast::function_call(helper, vec![argument.clone()]);
            };
            match read.coordinate {
                Coordinate::Normalized => wrap(&mut arguments[1], FLIP_Y),
                Coordinate::Projective => wrap(&mut arguments[1], FLIP_Y_PROJECTIVE),
                Coordinate::Texel { level } => {
                    let Some(level) = arguments.get(level).cloned() else {
                        return Visit::Children;
                    };
                    let size = ast::function_call("textureSize", vec![arguments[0].clone(), level]);
                    arguments[1] =
                        ast::function_call(FLIP_TEXEL_Y, vec![arguments[1].clone(), size]);
                }
            }
            for index in read.gradients {
                if let Some(argument) = arguments.get_mut(*index) {
                    wrap(argument, NEGATE_Y);
                }
            }
            // A product, not a call: an offset must stay a constant expression.
            if let Some(offset) = read.offset.and_then(|index| arguments.get_mut(index)) {
                let negating_y = ast::function_call("ivec2", vec![ast::int(1), ast::int(-1)]);
                *offset = ast::binary(glsl_ast::BinaryOpData::Mult, offset.clone(), negating_y);
            }
            self.wrapped_any = true;
            if read.gathers {
                *expr = glsl_ast::ExprData::Dot(
                    Box::new(expr.clone()),
                    glsl_ast::IdentifierData("wzyx".into()).into(),
                )
                .into();
                // Into the call, whose arguments may hold reads too, without wrapping it again.
                if let glsl_ast::ExprData::Dot(call, _) = &mut expr.content
                    && let glsl_ast::ExprData::FunCall(_, arguments) = &mut call.content
                {
                    for argument in arguments {
                        argument.visit_mut(self);
                    }
                }
                return Visit::Parent;
            }
            // Keep descending so nested calls (and the other arguments) are still visited.
            Visit::Children
        }
    }

    let defined = (translation_unit.0.iter())
        .filter_map(|declaration| match &declaration.content {
            glsl_ast::ExternalDeclarationData::FunctionDefinition(function) => Some(
                function
                    .content
                    .prototype
                    .content
                    .name
                    .content
                    .0
                    .to_string(),
            ),
            _ => None,
        })
        .collect();
    let mut visitor = FlipY {
        wrapped_any: false,
        defined,
        error: None,
    };
    translation_unit.visit_mut(&mut visitor);
    if let Some(error) = visitor.error {
        return Err(error);
    }

    if visitor.wrapped_any {
        let helpers = ast::parse(FLIP_HELPERS_GLSL)
            .internal_context("parsing the built-in flip-Y helpers")?;
        translation_unit.0.splice(0..0, helpers.0);
    }
    Ok(())
}

const FLIP_Y: &str = "_coollab_flip_y";
const FLIP_Y_PROJECTIVE: &str = "_coollab_flip_y_projective";
const FLIP_TEXEL_Y: &str = "_coollab_flip_texel_y";
const NEGATE_Y: &str = "_coollab_negate_y";
const FLIP_HELPERS_GLSL: &str = r"
vec2 _coollab_flip_y(vec2 coord) { return vec2(coord.x, 1.0 - coord.y); }
vec3 _coollab_flip_y_projective(vec3 coord) { return vec3(coord.x, coord.z - coord.y, coord.z); }
vec4 _coollab_flip_y_projective(vec4 coord) { return vec4(coord.x, coord.w - coord.y, coord.zw); }
ivec2 _coollab_flip_texel_y(ivec2 texel, ivec2 size) { return ivec2(texel.x, size.y - 1 - texel.y); }
vec2 _coollab_negate_y(vec2 vector) { return vec2(vector.x, -vector.y); }
";

/// What [`flip_y`] flips of a builtin read's arguments.
struct FlippedRead {
    coordinate: Coordinate,
    /// The arguments of its gradients, whose `y` it negates.
    gradients: &'static [usize],
    /// The argument of its offset, whose `y` it negates.
    offset: Option<usize>,
    /// Whether it returns four texels, which the flip reorders.
    gathers: bool,
}

/// What a builtin read's coordinate, its second argument, is.
enum Coordinate {
    Normalized,
    /// Divided by its last component.
    Projective,
    /// A texel of the level of the argument at this index.
    Texel {
        level: usize,
    },
}

/// The builtin reads of a texture by no coordinate a flip moves: a query, or `texture2DRect`'s
/// pixels, which its caller flips ([`flip_y`]).
const UNFLIPPED_BUILTIN_READS: &[&str] = &[
    "textureSize",
    "textureQueryLevels",
    "textureQueryLod",
    "textureSamples",
    "texture2DRect",
];

impl FlippedRead {
    /// The builtin read `function`'s; `None` for one of [`UNFLIPPED_BUILTIN_READS`] or no builtin
    /// read at all. Errs on any other builtin read ([`is_builtin_read`]): one we know no flip of.
    fn of(function: &str) -> Result<Option<Self>> {
        let read = |coordinate, gradients, offset, gathers| Self {
            coordinate,
            gradients,
            offset,
            gathers,
        };
        use Coordinate::{Normalized, Projective, Texel};
        Ok(Some(match function {
            "texture" | "textureLod" => read(Normalized, &[], None, false),
            "textureOffset" => read(Normalized, &[], Some(2), false),
            "textureLodOffset" => read(Normalized, &[], Some(3), false),
            "textureGrad" => read(Normalized, &[2, 3], None, false),
            "textureGradOffset" => read(Normalized, &[2, 3], Some(4), false),
            "textureProj" | "textureProjLod" => read(Projective, &[], None, false),
            "textureProjOffset" => read(Projective, &[], Some(2), false),
            "textureProjLodOffset" => read(Projective, &[], Some(3), false),
            "textureProjGrad" => read(Projective, &[2, 3], None, false),
            "textureProjGradOffset" => read(Projective, &[2, 3], Some(4), false),
            "textureGather" => read(Normalized, &[], None, true),
            "textureGatherOffset" => read(Normalized, &[], Some(2), true),
            "texelFetch" => read(Texel { level: 2 }, &[], None, false),
            "texelFetchOffset" => read(Texel { level: 2 }, &[], Some(3), false),
            unflipped if UNFLIPPED_BUILTIN_READS.contains(&unflipped) => return Ok(None),
            builtin if is_builtin_read(builtin) => {
                return Err(unsupported_error!(
                    "the texture read `{builtin}` is not supported"
                ));
            }
            _ => return Ok(None),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(code: &str) -> String {
        let mut tu = ast::parse(code).unwrap();
        strip_unknown_uniforms(&mut tu);
        ast::emit(&tu)
    }

    fn varyings(code: &str, stage: naga::ShaderStage, start: u32) -> String {
        let mut tu = ast::parse(code).unwrap();
        rewrite_varyings(&mut tu, stage, start).unwrap();
        ast::emit(&tu)
    }

    fn flip(code: &str) -> String {
        let mut tu = ast::parse(code).unwrap();
        flip_y(&mut tu).unwrap();
        ast::emit(&tu)
    }

    fn to_vulkan(code: &str) -> String {
        let mut tu = ast::parse(code).unwrap();
        opengl_to_vulkan(&mut tu, naga::ShaderStage::Fragment);
        ast::emit(&tu)
    }

    #[test]
    fn opengl_to_vulkan_renames_texture2d() {
        let result = to_vulkan("void main() { gl_FragColor = texture2D(s, uv); }");
        assert!(result.contains("texture(s, uv)"), "{result}");
        assert!(!result.contains("texture2D"), "{result}");
    }

    #[test]
    fn opengl_to_vulkan_leaves_texture2drect() {
        // texture2DRect has no Vulkan equivalent and must NOT be renamed (see doc).
        let result = to_vulkan("void main() { gl_FragColor = texture2DRect(s, p); }");
        assert!(result.contains("texture2DRect(s, p)"), "{result}");
    }

    #[test]
    fn flip_y_wraps_coord_of_texture_call() {
        let code = "void main() { gl_FragColor = texture(s, uv); }";
        let result = flip(code);
        assert!(result.contains("_coollab_flip_y(uv)"), "{result}");
        // The helper is injected, so the wrapped call resolves without the caller defining it.
        assert!(result.contains("_coollab_flip_y(vec2 coord)"), "{result}");
        // The sampler argument must stay untouched and the result must still parse.
        assert!(result.contains("texture("), "{result}");
        assert!(ast::parse(&result).is_ok(), "{result}");
    }

    /// A gather reads the flipped rows, its texels reordered into GL's order; its offset's `y`
    /// negated.
    #[test]
    fn flip_y_flips_a_gather_and_reorders_its_texels() {
        let result = flip("void main() { vec4 c = textureGatherOffset(s, uv, ivec2(1, 2), 3); }");
        let compact: String = result.split_whitespace().collect();
        assert!(
            compact.contains(
                "textureGatherOffset(s,_coollab_flip_y(uv),ivec2(1,2)*ivec2(1,-1),3).wzyx"
            ),
            "{result}"
        );
        assert!(ast::parse(&result).is_ok(), "{result}");
    }

    #[test]
    fn flip_y_flips_a_fetched_texel_by_the_height_of_its_level() {
        let result = flip("void main() { vec4 c = texelFetch(s, p, 1); }");
        let compact: String = result.split_whitespace().collect();
        assert!(
            compact.contains("texelFetch(s,_coollab_flip_texel_y(p,textureSize(s,1)),1)"),
            "{result}"
        );
    }

    #[test]
    fn flip_y_leaves_shader_without_texture_calls_untouched() {
        let code = "void main() { gl_FragColor = vec4(1.0); }";
        assert!(!flip(code).contains("_coollab_flip_y"));
    }

    /// A builtin read it knows no flip of would read upside down: refused, rather than missed.
    #[test]
    fn flip_y_refuses_a_builtin_read_it_cannot_flip() {
        let refused = |code: &str| flip_y(&mut ast::parse(code).unwrap()).is_err();
        assert!(refused(
            "void main() { gl_FragColor = texture2DLod(s, uv, 0.); }"
        ));
        assert!(!refused("void main() { ivec2 size = textureSize(s, 0); }"));
        assert!(!refused(
            "vec4 textureNoise(vec2 p) { return vec4(p, 0., 1.); }
             void main() { gl_FragColor = textureNoise(uv); }"
        ));
    }

    #[test]
    fn flip_y_handles_directive_in_statement_position() {
        // `#define` in statement position is resolved by glsl-lang's preprocessor,
        // and the coord is still wrapped.
        let code = "void main() {\n#define R 1\n vec4 c = texture(s, uv);\n}";
        assert!(flip(code).contains("_coollab_flip_y"));
    }

    // strip_unknown_uniforms re-emits through glsl-lang's transpiler, which normalizes
    // formatting (indentation, `1.0`->`1.`, block layout), so these assert the semantic
    // invariant - the `uniform` keyword is gone from bare uniforms, kept on blocks, and
    // the declaration's type/name survive - not the exact string.
    #[test]
    fn strip_unknown_uniforms_basic() {
        let result = strip("uniform vec4 MOUSE;");
        assert!(!result.contains("uniform"), "{result}");
        assert!(
            result.contains("vec4") && result.contains("MOUSE"),
            "{result}"
        );
    }

    #[test]
    fn strip_unknown_uniforms_with_precision() {
        let result = strip("uniform highp float x;");
        assert!(!result.contains("uniform"), "{result}");
        assert!(result.contains("float") && result.contains('x'), "{result}");
    }

    #[test]
    fn strip_unknown_uniforms_drops_layout_location() {
        // The whole qualifier goes, not just `uniform` - a leftover `layout(location)` on
        // a plain global is rejected by naga / clashes with our assigned varying locations.
        let result = strip("layout(location = 5) uniform vec4 X;");
        assert!(!result.contains("uniform"), "{result}");
        assert!(!result.contains("location"), "{result}");
        assert!(result.contains("vec4") && result.contains('X'), "{result}");
    }

    // Documents the INTENDED behaviour, not the current one: an unknown uniform block
    // should be neutralized into plain zero-init globals (its members), like bare
    // uniforms. Not implemented yet (see `strip_unknown_uniforms`); `#[ignore]`d so it
    // records the target without failing the suite. Remove `#[ignore]` once implemented.
    #[test]
    #[ignore = "unknown uniform blocks aren't neutralized yet; documents intended behaviour"]
    fn strip_unknown_uniforms_neutralizes_blocks() {
        let result = strip("uniform MyBlock { vec4 x; };");
        assert!(!result.contains("uniform"), "{result}");
        assert!(result.contains("vec4") && result.contains('x'), "{result}");
    }

    #[test]
    fn strip_unknown_uniforms_preserves_non_uniform_lines() {
        let result = strip("vec4 col = vec4(1.0);");
        assert!(result.contains("col"), "{result}");
        assert!(!result.contains("uniform"), "{result}");
    }

    #[test]
    fn strip_unknown_uniforms_mixed_code() {
        let result = strip("float x = 1.0;\nuniform vec4 MOUSE;\nvoid main() {}");
        assert!(!result.contains("uniform"), "{result}");
        assert!(result.contains("MOUSE"), "{result}");
        assert!(result.contains("void main"), "{result}");
    }

    #[test]
    fn rewrite_varyings_assigns_sequential_locations() {
        let output = varyings(
            "in vec2 a;\nin vec3 b;\nin vec4 c;",
            naga::ShaderStage::Fragment,
            0,
        );
        assert_eq!(output.matches("layout").count(), 3, "{output}");
        assert!(output.contains("location = 0"), "{output}");
        assert!(output.contains("location = 1"), "{output}");
        assert!(output.contains("location = 2"), "{output}");
    }

    #[test]
    fn rewrite_varyings_increments_by_matrix_size() {
        // mat2 consumes 2 locations, so the following vec2 lands at location 2.
        let output = varyings("in mat2 m;\nin vec2 v;", naga::ShaderStage::Fragment, 0);
        assert!(output.contains("location = 0"), "{output}");
        assert!(output.contains("location = 2"), "{output}");
        assert!(!output.contains("location = 1"), "{output}");
    }

    #[test]
    fn rewrite_varyings_swaps_varying_to_in_for_fragment() {
        let output = varyings("varying vec2 uv;", naga::ShaderStage::Fragment, 1);
        assert!(!output.contains("varying"), "{output}");
        assert!(output.contains("in vec2"), "{output}");
        assert!(output.contains("location = 1"), "{output}");
    }

    #[test]
    fn rewrite_varyings_swaps_varying_to_out_for_vertex() {
        let output = varyings("varying vec2 uv;", naga::ShaderStage::Vertex, 1);
        assert!(!output.contains("varying"), "{output}");
        assert!(output.contains("out vec2"), "{output}");
    }

    #[test]
    fn rewrite_varyings_skips_already_located() {
        // An explicit location is left untouched (no second location assigned).
        let output = varyings(
            "layout(location = 5) in vec2 uv;",
            naga::ShaderStage::Fragment,
            0,
        );
        assert!(output.contains("location = 5"), "{output}");
        assert!(!output.contains("location = 0"), "{output}");
    }
}
