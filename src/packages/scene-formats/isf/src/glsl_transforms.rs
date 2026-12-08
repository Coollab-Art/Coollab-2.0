//! ISF-specific AST transforms (generic glsl compat lives in `shader_utils::apply_imported_glsl_fixes`).

use super::compile::{
    norm_pixel_function_name, pixel_function_name, sample_function_name, size_field_name,
};
use shader_utils::ast::{
    self, Host as _, HostMut as _, Visit, Visitor, VisitorMut, ast as glsl_ast,
};
use shader_utils::{InitializerScope, alias_images_as_samplers};
use utils::Result;
use utils::user_error;

/// Some v2 shaders in the wild still ship the v1 spellings. See `20-ISF Versions.md`.
pub fn isf_v1_to_v2(translation_unit: &mut ast::TranslationUnit) {
    ast::rename_identifiers(
        translation_unit,
        &[
            ("vv_FragNormCoord", "isf_FragNormCoord"),
            ("vv_vertShaderInit", "isf_vertShaderInit"),
        ],
    );
}

pub fn rename_vertex_main(translation_unit: &mut ast::TranslationUnit) {
    ast::rename_identifiers(
        translation_unit,
        &[
            ("gl_Position", "_isf_gl_Position"),
            ("main", "_isf_user_main"),
        ],
    );
}

/// Expands the `IMG_*` macros reading each of `image_names` into the GLSL reads they stand for,
/// as the shader wrote them (GL coordinates, `(0, 0)` bottom-left), so that
/// `shader_utils::rewrite_image_reads` sees every read of those images in one vocabulary:
/// `IMG_NORM_PIXEL` a `texture`, `IMG_THIS_PIXEL` a `texture` at `isf_FragNormCoord`,
/// `IMG_PIXEL` a `texture2DRect`, `IMG_SIZE` and `_<image>_imgRect` a `textureSize`. Ignores
/// shadowing, as [`expand_image_calls`] does: the macros are preprocessor macros.
pub fn expand_image_macros_into_reads(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
) {
    expand_image_macros(translation_unit, image_names, macro_as_read, image_size);
}

/// Expands in `translation_unit` each call whose first argument is one of `image_names`, into what
/// `expand_call` gives for it (the function called, the image, the arguments, the image first),
/// and each `_<image>_imgRect` - an ISF-internal `vec4` some shaders read instead of `IMG_SIZE()`,
/// its origin always `(0, 0)` here - into its origin then what `size` gives for the image. Ignores
/// shadowing: `IMG_*` are preprocessor macros, so the image wins over a local of the same name
/// (`167-Sampler Alias Scope Resolution.md`). Descends into what it expands, so a call nested in
/// an argument expands too.
fn expand_image_macros(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
    expand_call: impl Fn(&str, &str, &[glsl_ast::Expr]) -> Option<glsl_ast::Expr>,
    size: impl Fn(&str) -> glsl_ast::Expr,
) {
    if image_names.is_empty() {
        return;
    }
    struct Expand<'a, Call, Size> {
        image_names: &'a [String],
        expand_call: Call,
        size: Size,
    }
    impl<Call, Size> VisitorMut for Expand<'_, Call, Size>
    where
        Call: Fn(&str, &str, &[glsl_ast::Expr]) -> Option<glsl_ast::Expr>,
        Size: Fn(&str) -> glsl_ast::Expr,
    {
        fn visit_expr(&mut self, expr: &mut glsl_ast::Expr) -> Visit {
            let replacement = match &expr.content {
                glsl_ast::ExprData::FunCall(fun_identifier, arguments) => {
                    ast::function_name(fun_identifier).and_then(|function| {
                        let image = first_argument_image_name(arguments, self.image_names)?;
                        (self.expand_call)(function, &image, arguments)
                    })
                }
                glsl_ast::ExprData::Variable(identifier) => {
                    let name = identifier.content.0.as_str();
                    (self.image_names.iter())
                        .find(|image| name == format!("_{image}_imgRect"))
                        .map(|image| {
                            ast::function_call(
                                "vec4",
                                vec![ast::float(0.0), ast::float(0.0), (self.size)(image)],
                            )
                        })
                }
                _ => None,
            };
            if let Some(replacement) = replacement {
                *expr = replacement;
            }
            Visit::Children
        }
    }
    translation_unit.visit_mut(&mut Expand {
        image_names,
        expand_call,
        size,
    });
}

/// The read the ISF macro `name` reading `image` with `arguments` (the image first) stands for.
fn macro_as_read(name: &str, image: &str, arguments: &[glsl_ast::Expr]) -> Option<glsl_ast::Expr> {
    let with_rest = |function: &str| {
        let mut read_arguments = vec![ast::variable(image)];
        read_arguments.extend(arguments.iter().skip(1).cloned());
        ast::function_call(function, read_arguments)
    };
    match name {
        "IMG_NORM_THIS_PIXEL" | "IMG_THIS_NORM_PIXEL" | "IMG_THIS_PIXEL" => {
            Some(ast::function_call(
                "texture",
                vec![ast::variable(image), ast::variable("isf_FragNormCoord")],
            ))
        }
        "IMG_NORM_PIXEL" if arguments.len() >= 2 => Some(with_rest("texture")),
        "IMG_PIXEL" if arguments.len() >= 2 => Some(with_rest("texture2DRect")),
        "IMG_SIZE" => Some(image_size(image)),
        _ => None,
    }
}

/// `vec2(textureSize(image, 0))`: the size of `image`, in pixels.
fn image_size(image: &str) -> glsl_ast::Expr {
    ast::function_call(
        "vec2",
        vec![ast::function_call(
            "textureSize",
            vec![ast::variable(image), ast::int(0)],
        )],
    )
}

/// Run the image-dependent passes in the order they must happen: expand ISF image macros,
/// alias bare image names to `sampler2D(...)` (leaving only genuine sampler uses), then
/// verify nothing image-like was left unexpanded. Run once per stage, after `image_names`
/// are known.
pub fn apply_image_passes(
    translation_unit: &mut ast::TranslationUnit,
    image_names: &[String],
) -> Result<()> {
    expand_image_calls(translation_unit, image_names);
    sampler_alias(translation_unit, image_names);
    verify_no_unexpanded_image_calls(translation_unit, image_names)
}

/// Only calls whose first argument is a known image name are expanded; anything else is left in
/// place for `verify_no_unexpanded_image_calls` to flag. See `21-ISF Image Sampling Macro Expansion.md`.
///
/// Matches by name and, unlike [`sampler_alias`], deliberately ignores shadowing
/// ([`expand_image_macros`]).
fn expand_image_calls(translation_unit: &mut ast::TranslationUnit, image_names: &[String]) {
    expand_image_macros(
        translation_unit,
        image_names,
        expand_one_image_call,
        |image| ast::variable(&size_field_name(image)),
    );
}

/// What the call of `name` reading `image` with `arguments` (the image first) becomes; `None`
/// (left for the check to flag) when `name` is no ISF image function.
fn expand_one_image_call(
    name: &str,
    image: &str,
    arguments: &[glsl_ast::Expr],
) -> Option<glsl_ast::Expr> {
    match name {
        "IMG_NORM_THIS_PIXEL" | "IMG_THIS_NORM_PIXEL" | "IMG_THIS_PIXEL" => {
            Some(ast::function_call(
                &norm_pixel_function_name(image),
                vec![ast::variable("isf_FragNormCoord")],
            ))
        }
        "IMG_SIZE" => Some(ast::variable(&size_field_name(image))),
        "IMG_NORM_PIXEL" => Some(ast::function_call(
            &norm_pixel_function_name(image),
            vec![arguments.get(1)?.clone()],
        )),
        // texture2DRect samples in pixel coords, like IMG_PIXEL. Vulkan has no rectangle
        // textures, so we emulate it with the per-image pixel helper. See `79-GLSL AST.md`.
        "IMG_PIXEL" | "texture2DRect" => Some(ast::function_call(
            &pixel_function_name(image),
            vec![arguments.get(1)?.clone()],
        )),
        // Direct sampling of an image (`texture2D` renamed by `opengl_to_vulkan`, coord
        // already wrapped by `flip_y`) goes through the deterministic per-image sampler
        // instead of a hardware sampler2D alias. An optional bias argument is dropped:
        // the reference implementation (VVISF) has no mipmaps, so GL ignores it there too.
        // Images passed as `sampler2D` values to user functions still sample in hardware
        // (see `sampler_alias`). See `132-Texture Sampling and VVISF Parity.md`.
        "texture" => Some(ast::function_call(
            &sample_function_name(image),
            vec![arguments.get(1)?.clone()],
        )),
        _ => None,
    }
}

/// Lets an image be passed as a `sampler2D` value to user-defined functions (e.g.
/// `tex3D(iChannel0, ...)`). Runs after `expand_image_calls`, so the bare image-name references
/// left are the ones no `IMG_*` macro consumed. Real ISF shaders reuse a `PASSES` target name as
/// a local, which keeps its own meaning.
fn sampler_alias(translation_unit: &mut ast::TranslationUnit, image_names: &[String]) {
    // `ExcludesDeclaredNames` because `vec4 lastRow = IMG_PIXEL(lastRow, ...)` must read the
    // image in its own initializer: the macro pasted that name in before GLSL scoping applied.
    alias_images_as_samplers(
        translation_unit,
        image_names,
        InitializerScope::ExcludesDeclaredNames,
    );
}

/// Direct `texture` sampling is NOT checked: a non-image first argument there is valid
/// (it may be a `sampler2D` function parameter). See `21-ISF Image Sampling Macro Expansion.md`.
fn verify_no_unexpanded_image_calls(
    translation_unit: &ast::TranslationUnit,
    image_names: &[String],
) -> Result<()> {
    if image_names.is_empty() {
        return Ok(());
    }

    struct Check {
        found: Option<(String, String)>,
    }
    impl Visitor for Check {
        fn visit_expr(&mut self, expr: &glsl_ast::Expr) -> Visit {
            if self.found.is_some() {
                return Visit::Parent;
            }
            if let glsl_ast::ExprData::FunCall(fun_identifier, arguments) = &expr.content
                && let Some(function) = ast::function_name(fun_identifier)
                && is_checked_image_function(function)
            {
                self.found = Some((function.to_owned(), first_argument_description(arguments)));
                return Visit::Parent;
            }
            Visit::Children
        }
    }

    let mut check = Check { found: None };
    translation_unit.visit(&mut check);
    let Some((func_name, first_arg)) = check.found else {
        return Ok(());
    };
    Err(user_error!(
        r#"{func_name}({first_arg}, ...) references unknown image "{first_arg}" - the images are: {}"#,
        image_names.join(", ")
    )
    .fix("sample images with the ISF image functions (IMG_NORM_PIXEL, IMG_PIXEL, ...), which handle the Y coordinate"))
}

fn is_checked_image_function(name: &str) -> bool {
    matches!(
        name,
        "IMG_NORM_THIS_PIXEL"
            | "IMG_THIS_NORM_PIXEL"
            | "IMG_THIS_PIXEL"
            | "IMG_SIZE"
            | "IMG_NORM_PIXEL"
            | "IMG_PIXEL"
            // Expanded per-image like the macros - it needs the image size for pixel->normalized conversion.
            | "texture2DRect"
    )
}

fn first_argument_image_name(
    arguments: &[glsl_ast::Expr],
    image_names: &[String],
) -> Option<String> {
    let glsl_ast::ExprData::Variable(identifier) = &arguments.first()?.content else {
        return None;
    };
    let name = identifier.content.0.as_str();
    image_names
        .iter()
        .find(|image| image.as_str() == name)
        .cloned()
}

fn first_argument_description(arguments: &[glsl_ast::Expr]) -> String {
    match arguments.first().map(|argument| &argument.content) {
        Some(glsl_ast::ExprData::Variable(identifier)) => identifier.content.0.as_str().to_owned(),
        _ => "...".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each macro reading an image expands, one nested in another's argument included, and its
    /// `_<image>_imgRect` into its origin and its size; a call reading no image stays.
    #[test]
    fn image_macros_expand_wherever_they_are_nested() {
        let mut translation_unit = ast::parse(
            "void main() { vec4 c = IMG_NORM_PIXEL(img, IMG_NORM_PIXEL(img, uv).xy) + _img_imgRect + IMG_NORM_PIXEL(other, uv); }",
        )
        .unwrap();
        expand_image_macros(
            &mut translation_unit,
            &["img".to_owned()],
            |function, image, _| Some(ast::function_call(&format!("{function}_{image}"), vec![])),
            |image| ast::variable(&format!("size_of_{image}")),
        );
        let code = ast::emit(&translation_unit);
        assert!(!code.contains("IMG_NORM_PIXEL(img"), "{code}");
        assert!(code.contains("IMG_NORM_PIXEL_img()"), "{code}");
        assert!(code.contains("size_of_img"), "{code}");
        assert!(code.contains("IMG_NORM_PIXEL(other"), "{code}");
    }

    /// Runs only this file's passes (`apply_image_passes`) on input already in the Vulkan +
    /// ISF convention (`texture` not `texture2D`, coords pre-flipped). The `texture2D` rename
    /// and Y-flip are `imported_glsl_fixes`' job, tested over there - so these stay pure unit tests
    /// of the image passes.
    fn process(code: &str, image_names: &[&str]) -> Result<String> {
        let names: Vec<String> = image_names.iter().map(|name| (*name).to_owned()).collect();
        let mut translation_unit = ast::parse(code)?;
        apply_image_passes(&mut translation_unit, &names)?;
        Ok(ast::emit(&translation_unit))
    }

    /// As [`process`], wrapping a statement fragment in a `main` body so bare
    /// expressions (the natural unit of these tests) form a valid translation unit.
    fn process_body(body: &str, image_names: &[&str]) -> Result<String> {
        process(&format!("void main() {{ {body} }}"), image_names)
    }

    fn ok_body(body: &str, image_names: &[&str]) -> String {
        process_body(body, image_names).unwrap()
    }

    // glsl-lang's transpiler normalizes formatting (e.g. `2.0`->`2.`, drops
    // indentation), so these assert semantic invariants via `.contains` rather than
    // exact strings. See `79-GLSL AST.md`.

    #[test]
    fn expand_img_norm_pixel() {
        assert!(
            ok_body("vec4 c = IMG_NORM_PIXEL(my_image, uv);", &["my_image"])
                .contains("_coollab_img_norm_pixel_my_image(uv)")
        );
    }

    #[test]
    fn expand_img_pixel() {
        assert!(
            ok_body(
                "vec4 c = IMG_PIXEL(my_image, gl_FragCoord.xy);",
                &["my_image"]
            )
            .contains("_coollab_img_pixel_my_image(gl_FragCoord.xy)")
        );
    }

    #[test]
    fn expand_img_this_pixel() {
        assert!(
            ok_body("vec4 c = IMG_THIS_PIXEL(my_image);", &["my_image"])
                .contains("_coollab_img_norm_pixel_my_image(isf_FragNormCoord)")
        );
    }

    #[test]
    fn expand_img_norm_this_pixel() {
        assert!(
            ok_body("vec4 c = IMG_NORM_THIS_PIXEL(my_image);", &["my_image"])
                .contains("_coollab_img_norm_pixel_my_image(isf_FragNormCoord)")
        );
    }

    #[test]
    fn expand_img_this_norm_pixel() {
        assert!(
            ok_body("vec4 c = IMG_THIS_NORM_PIXEL(my_image);", &["my_image"])
                .contains("_coollab_img_norm_pixel_my_image(isf_FragNormCoord)")
        );
    }

    #[test]
    fn expand_img_size() {
        assert!(
            ok_body("vec2 s = IMG_SIZE(my_image);", &["my_image"]).contains("my_imageCoollabSize")
        );
    }

    #[test]
    fn expand_texture_direct_call() {
        // texture(imageName, coord) -> the deterministic per-image sampling helper.
        let result = ok_body("vec4 c = texture(iChannel0, uv);", &["iChannel0"]);
        assert!(result.contains("_coollab_sample_iChannel0(uv)"), "{result}");
    }

    #[test]
    fn expand_texture_direct_call_drops_bias() {
        // The bias argument is dropped: the reference implementation (VVISF) has no
        // mipmaps, so GL ignores it there too.
        let result = ok_body("vec4 c = texture(iChannel0, uv, 2.0);", &["iChannel0"]);
        // The full call including closing paren: a kept bias would make this `(uv, 2.)`.
        assert!(result.contains("_coollab_sample_iChannel0(uv)"), "{result}");
    }

    #[test]
    fn expand_texture_does_not_match_sampler2d() {
        // texture(sampler2D(...), ...) must NOT get a sampler alias - sampler2D is not an
        // image name, so the inner constructor is left as-is.
        let result = ok_body(
            "vec4 c = texture(sampler2D(tex, sampler), uv);",
            &["my_image"],
        );
        assert!(result.contains("sampler2D(tex, sampler)"), "{result}");
    }

    #[test]
    fn expand_nested_parens_in_coord() {
        assert!(
            ok_body(
                "vec4 c = IMG_NORM_PIXEL(my_image, vec2(a, b));",
                &["my_image"]
            )
            .contains("_coollab_img_norm_pixel_my_image(vec2(a, b))")
        );
    }

    #[test]
    fn expand_deeply_nested_parens() {
        assert!(
            ok_body(
                "vec4 c = IMG_PIXEL(my_image, foo(bar(x, y), z));",
                &["my_image"]
            )
            .contains("_coollab_img_pixel_my_image(foo(bar(x, y), z))")
        );
    }

    #[test]
    fn expand_multiple_calls_on_same_line() {
        let result = ok_body(
            "vec4 c = mix(IMG_NORM_PIXEL(a, uv1), IMG_NORM_PIXEL(b, uv2), 0.5);",
            &["a", "b"],
        );
        assert!(
            result.contains("_coollab_img_norm_pixel_a(uv1)"),
            "{result}"
        );
        assert!(
            result.contains("_coollab_img_norm_pixel_b(uv2)"),
            "{result}"
        );
    }

    #[test]
    fn expand_multiple_images() {
        let result = ok_body(
            "vec4 c = IMG_THIS_PIXEL(inputImage) + IMG_PIXEL(feedbackBuffer, loc);",
            &["inputImage", "feedbackBuffer"],
        );
        assert!(
            result.contains("_coollab_img_norm_pixel_inputImage(isf_FragNormCoord)"),
            "{result}"
        );
        assert!(
            result.contains("_coollab_img_pixel_feedbackBuffer(loc)"),
            "{result}"
        );
    }

    #[test]
    fn expand_unknown_image_name_gives_error() {
        let err = process_body("vec4 c = IMG_NORM_PIXEL(unknown1234, uv);", &["my_image"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown1234"), "{err}");
        assert!(err.contains("my_image"), "{err}");
    }

    #[test]
    fn expand_partial_image_name_gives_error() {
        // "my_image" must not match "my_imageExtra", so my_imageExtra stays unexpanded and errors.
        let err = process_body("vec4 c = IMG_THIS_PIXEL(my_imageExtra);", &["my_image"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("my_imageExtra"), "{err}");
    }

    #[test]
    fn expand_img_size_in_expression() {
        assert!(
            ok_body(
                "vec2 s = IMG_SIZE(my_image) / vec2(1000, 562);",
                &["my_image"]
            )
            .contains("my_imageCoollabSize")
        );
    }

    #[test]
    fn expand_img_rect_swizzle_zw() {
        assert!(
            ok_body("vec2 x = _inputImage_imgRect.zw * uv;", &["inputImage"])
                .contains("vec4(0., 0., inputImageCoollabSize).zw")
        );
    }

    #[test]
    fn expand_img_rect_single_component() {
        assert!(
            ok_body("float x = _my_image_imgRect.z / 2.0;", &["my_image"])
                .contains("vec4(0., 0., my_imageCoollabSize).z")
        );
    }

    #[test]
    fn expand_img_rect_multiple_images() {
        let result = ok_body(
            "vec2 x = _inputImage_imgRect.zw + _maskImage_imgRect.zw;",
            &["inputImage", "maskImage"],
        );
        assert!(
            result.contains("vec4(0., 0., inputImageCoollabSize).zw"),
            "{result}"
        );
        assert!(
            result.contains("vec4(0., 0., maskImageCoollabSize).zw"),
            "{result}"
        );
    }

    #[test]
    fn expand_no_images_leaves_calls_unexpanded_without_error() {
        // No images defined -> no expansion and no check error (naga reports it later).
        let result = ok_body("vec4 c = IMG_NORM_PIXEL(my_image, uv);", &[]);
        assert!(result.contains("IMG_NORM_PIXEL"), "{result}");
    }

    #[test]
    fn expand_texture2d_rect_uses_pixel_coords() {
        assert!(
            ok_body(
                "vec4 c = texture2DRect(my_image, pixelCoord);",
                &["my_image"]
            )
            .contains("_coollab_img_pixel_my_image(pixelCoord)")
        );
    }

    #[test]
    fn expand_texture_and_texture2d_rect_coexist() {
        // texture(my_image, ...) -> deterministic sampling helper (normalized coords);
        // texture2DRect(my_image, ...) -> per-image pixel helper.
        let result = ok_body(
            "vec4 c = texture(my_image, normCoord) + texture2DRect(my_image, pixelCoord);",
            &["my_image"],
        );
        assert!(
            result.contains("_coollab_sample_my_image(normCoord)"),
            "{result}"
        );
        assert!(
            result.contains("_coollab_img_pixel_my_image(pixelCoord)"),
            "{result}"
        );
    }

    #[test]
    fn expand_texture2d_rect_unknown_image_gives_error() {
        let err = process_body("vec4 c = texture2DRect(badName, coord);", &["my_image"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("badName"), "{err}");
    }

    #[test]
    fn expand_texture_unknown_name_not_an_error() {
        // texture() with a non-image first arg is valid (could be a sampler2D parameter):
        // not flagged, and the unknown name is left untouched.
        let result = ok_body("vec4 c = texture(typo, uv);", &["my_image"]);
        assert!(result.contains("texture(typo, uv)"), "{result}");
    }

    #[test]
    fn user_defined_texture_function_not_flagged() {
        // User defines their own texture() and calls it - should not error.
        let code = "vec4 texture(vec2 p) { return vec4(p, 0., 1.); }\n vec4 c = texture(uv);";
        assert!(process(code, &["startImage"]).is_ok());
    }

    #[test]
    fn user_defined_texture_still_expands_image_calls() {
        let code = "vec4 texture(vec2 p) { return IMG_NORM_PIXEL(my_image, p); }\nvoid main() {}";
        let result = process(code, &["my_image"]).unwrap();
        assert!(
            result.contains("_coollab_img_norm_pixel_my_image(p)"),
            "{result}"
        );
    }

    #[test]
    fn isf_image_functions_still_flagged_with_user_defined_texture() {
        let code = "vec4 texture(vec2 p) { return vec4(0.); }\nvoid main() { IMG_NORM_PIXEL(unknown, uv); }";
        assert!(process(code, &["my_image"]).is_err());
    }

    // `sampler_alias`, at the ISF level. The scope rules themselves are covered generically in
    // `shader_utils::scoped_rewrite`; these cover what only ISF can show - the `IMG_*` interaction and
    // the binding spelling.

    /// The case no by-name heuristic can pass: `img` is a local in one function and a genuine
    /// sampler argument in another, so exactly one of the two occurrences must be rewritten.
    /// This is why the pass resolves scopes rather than filtering the name list.
    #[test]
    fn shadowed_in_one_function_and_sampled_in_another() {
        let result = process(
            r"vec4 helper(sampler2D tex, vec2 uv) { return texture(tex, uv); }
              vec4 shadows() { vec4 img = vec4(0.); return vec4(img.x); }
              void main() { gl_FragColor = helper(img, isf_FragNormCoord); }",
            &["img"],
        )
        .unwrap();
        assert!(
            result.contains("sampler2D(imgCoollabTexture, imgCoollabSampler)"),
            "{result}"
        );
        assert!(result.contains("img.x"), "{result}"); // the local, untouched
    }

    /// `time_glitch_rgb.fs`'s shape: a `PASSES` target read through `IMG_PIXEL` into a local of
    /// the same name. The macro means the image; every later use means the local.
    #[test]
    fn local_shadowing_a_pass_target_is_not_aliased() {
        let result = ok_body(
            r"vec4 my_image = IMG_PIXEL(my_image, c);
              float x = my_image.x;",
            &["my_image"],
        );
        assert!(
            result.contains("_coollab_img_pixel_my_image(c)"),
            "{result}"
        );
        assert!(result.contains("my_image.x"), "{result}");
        assert!(!result.contains("sampler2D("), "{result}");
    }

    #[test]
    fn an_unshadowed_image_is_still_aliased() {
        // The case the alias was written for: passing an image to a user function taking a
        // `sampler2D`. See `41-Sampler Alias and Inline Y-Flip.md`.
        let result = ok_body("vec4 c = tex3D(iChannel0, p, n);", &["iChannel0"]);
        assert!(
            result.contains(
                "tex3D(sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler), p, n)"
            ),
            "{result}"
        );
    }
}
