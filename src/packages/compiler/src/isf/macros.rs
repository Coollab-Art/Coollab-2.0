//! ISF-specific text transformations (NOT generic Vulkan compat). The ISF
//! spec uses host-side string find-and-replace -- not int-based runtime
//! dispatch -- to bind image arguments to per-image sampling helpers, so we
//! do the same for behavioural parity with VVISFKit. See post-mortem 21.

use crate::error::*;
use crate::glsl::*;

/// Aliases used by ISF v1 shaders for what v2 calls `isf_FragNormCoord` /
/// `isf_vertShaderInit`. Some v2 shaders in the wild still ship the v1
/// spellings. See post-mortem 20.
pub fn isf_v1_to_v2_compat(code: &str) -> String {
    let code = replace_keyword(code, "vv_FragNormCoord", "isf_FragNormCoord");
    replace_keyword(&code, "vv_vertShaderInit", "isf_vertShaderInit")
}

/// ISF image function names that should be fully expanded after processing.
/// If any remain in the code after expansion, it means the image name wasn't found.
const ISF_IMAGE_FUNCTIONS: &[&str] = &[
    "IMG_NORM_THIS_PIXEL",
    "IMG_THIS_NORM_PIXEL",
    "IMG_THIS_PIXEL",
    "IMG_SIZE",
    "IMG_NORM_PIXEL",
    "IMG_PIXEL",
];

enum Expansion {
    /// func_name(imageName) - no coordinate argument
    OneArg(fn(&str) -> String),
    /// func_name(imageName, coord) - with coordinate argument
    TwoArg(fn(&str, &str) -> String),
}

struct Pattern {
    func_name: &'static str,
    expansion: Expansion,
}

/// Expand ISF image-related calls in user code to per-image function calls.
///
/// Handles: IMG_NORM_PIXEL, IMG_PIXEL, IMG_THIS_PIXEL, IMG_NORM_THIS_PIXEL, IMG_THIS_NORM_PIXEL,
/// IMG_SIZE, and direct `texture(imageName, ...)` calls.
///
/// This matches the official ISF implementation (VVISFKit) which uses host-side string replacement
/// rather than int-based runtime dispatch.
///
/// Returns an error if an ISF image function is called with an image name that doesn't exist.
pub fn expand_isf_image_calls(code: &str, image_names: &[String]) -> Result<String> {
    if image_names.is_empty() {
        return Ok(code.to_owned());
    }

    let mut result = code.to_owned();
    for pattern in isf_image_call_patterns() {
        for image_name in image_names {
            result =
                expand_single_pattern(&result, pattern.func_name, image_name, &pattern.expansion);
        }
    }

    // ISF provides `_imageName_imgRect` (vec4: origin at .xy, size at .zw).
    // Origin is always (0,0), size comes from the CoollabSize uniform.
    // See `21-ISF Image Sampling Macro Expansion.md`.
    for image_name in image_names {
        result = replace_keyword(
            &result,
            &format!("_{image_name}_imgRect"),
            &format!("vec4(0.0, 0.0, {image_name}CoollabSize)"),
        );
    }

    // Replace remaining standalone image name references with combined sampler constructors,
    // so the image name can be passed as a sampler2D value to user-defined functions
    // (e.g. `tex3D(iChannel0, ...)` where tex3D takes a `sampler2D` parameter).
    // See `41-Sampler Alias and Inline Y-Flip.md`.
    for image_name in image_names {
        result = replace_keyword(
            &result,
            image_name,
            &format!("sampler2D({image_name}CoollabTexture, {image_name}CoollabSampler)"),
        );
    }

    // Flip Y on every texture2D/texture call so OpenGL-style ISF code works under Vulkan's Y convention.
    // Running this after sampler aliases catches both direct calls (texture2D(sampler2D(...), coord))
    // and indirect calls through function parameters (texture2D(tex, coord)).
    // See `41-Sampler Alias and Inline Y-Flip.md`.
    for func_name in &["texture2D", "texture"] {
        result = flip_y_in_texture_calls(&result, func_name);
    }

    // Any ISF image call left at this point references an image that doesn't exist.
    check_unexpanded_image_calls(&result, image_names)?;

    Ok(result)
}

/// Pattern table for ISF image-related calls. Ordering matters: longer prefixes come
/// first so substring matches don't intercept the more specific name (e.g. IMG_NORM_THIS_PIXEL
/// before IMG_NORM_PIXEL, texture2DRect before texture2D).
///
/// `texture2D` and `texture` are deliberately absent - they go through sampler aliases +
/// inline Y-flip, which also handles indirect sampler2D usage via function parameters.
fn isf_image_call_patterns() -> [Pattern; 7] {
    [
        // 1-arg patterns first
        Pattern {
            func_name: "IMG_NORM_THIS_PIXEL",
            expansion: Expansion::OneArg(|name| {
                format!("_coollab_img_norm_pixel_{name}(isf_FragNormCoord)")
            }),
        },
        Pattern {
            func_name: "IMG_THIS_NORM_PIXEL",
            expansion: Expansion::OneArg(|name| {
                format!("_coollab_img_norm_pixel_{name}(isf_FragNormCoord)")
            }),
        },
        Pattern {
            func_name: "IMG_THIS_PIXEL",
            expansion: Expansion::OneArg(|name| {
                format!("_coollab_img_norm_pixel_{name}(isf_FragNormCoord)")
            }),
        },
        Pattern {
            func_name: "IMG_SIZE",
            expansion: Expansion::OneArg(|name| format!("{name}CoollabSize")),
        },
        // 2-arg patterns
        Pattern {
            func_name: "IMG_NORM_PIXEL",
            expansion: Expansion::TwoArg(|name, coord| {
                format!("_coollab_img_norm_pixel_{name}({coord})")
            }),
        },
        Pattern {
            func_name: "IMG_PIXEL",
            expansion: Expansion::TwoArg(|name, coord| {
                format!("_coollab_img_pixel_{name}({coord})")
            }),
        },
        // texture2DRect uses pixel coords. Must come before texture2D (substring match).
        // Processed here, before opengl_to_vulkan_compat, so we can still distinguish it from
        // texture2D/texture (the compat pass would collapse them all to `texture`).
        Pattern {
            func_name: "texture2DRect",
            expansion: Expansion::TwoArg(|name, coord| {
                format!("_coollab_img_pixel_{name}({coord})")
            }),
        },
    ]
}

/// After expansion, any remaining ISF image function calls indicate a problem -
/// the image name wasn't found in the ISF INPUTS/IMPORTED metadata.
///
/// Checks ISF-specific functions (IMG_NORM_PIXEL, IMG_PIXEL, etc.) and texture2DRect
/// (which is still expanded per-image because it needs the image size for pixel->normalized
/// coordinate conversion).
/// Direct texture sampling calls (texture2D, texture) are handled by sampler aliases
/// + inline Y-flip, which also supports indirect sampler2D usage through function parameters.
///
/// This check runs on user code before the preamble is added, so our generated
/// `_coollab_img_*` helper functions won't trigger false positives.
fn check_unexpanded_image_calls(code: &str, image_names: &[String]) -> Result<()> {
    let bytes = code.as_bytes();

    let list_available_image_names = || {
        if image_names.is_empty() {
            "No images are defined in the JSON".to_owned()
        } else {
            format!("Available images: {}", image_names.join(", "))
        }
    };

    // texture2DRect is still expanded per-image (needs image size for pixel coords),
    // so remaining calls indicate an unknown image - same as ISF image functions.
    let checked_functions = ISF_IMAGE_FUNCTIONS.iter().copied().chain(["texture2DRect"]);
    for func_name in checked_functions {
        let func_bytes = func_name.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if there_is_keyword_at(bytes, i, func_bytes) {
                let after_func = skip_whitespace(bytes, i + func_bytes.len());
                if after_func < bytes.len()
                    && bytes[after_func] == b'('
                    && let Some(close_paren) = find_matching_paren(bytes, after_func)
                {
                    let inner = &code[after_func + 1..close_paren];
                    let first_arg = first_top_level_arg(inner);
                    return Err(format!(
                        r#"{func_name}({first_arg}, ...) references unknown image "{first_arg}".
Use ISF image functions (IMG_NORM_PIXEL, IMG_PIXEL, etc.) to sample images with correct Y-coordinate handling. {}"#,
                        list_available_image_names()
                    )
                    .into());
                }
            }
            i += 1;
        }
    }

    Ok(())
}

/// Expand all occurrences of `func_name(image_name, ...)` or `func_name(image_name)` in `code`.
// TODO(ISF): same `bytes[i] as char` issue as replace_keyword - switch to Vec<u8> if reused outside ISF.
fn expand_single_pattern(
    code: &str,
    func_name: &str,
    image_name: &str,
    expansion: &Expansion,
) -> String {
    let bytes = code.as_bytes();
    let func_bytes = func_name.as_bytes();
    let image_bytes = image_name.as_bytes();
    let mut result = String::with_capacity(code.len());
    let mut i = 0;

    while i < bytes.len() {
        // Check for func_name as standalone keyword
        if !there_is_keyword_at(bytes, i, func_bytes) {
            result.push(bytes[i] as char);
            i += 1;
            continue;
        }

        let after_func = i + func_bytes.len();
        let after_ws = skip_whitespace(bytes, after_func);

        // Must be followed by (
        if after_ws >= bytes.len() || bytes[after_ws] != b'(' {
            result.push_str(func_name);
            i = after_func;
            continue;
        }

        let open_paren = after_ws;
        let after_open = skip_whitespace(bytes, open_paren + 1);

        // First argument must be our image name as a standalone keyword
        if !there_is_keyword_at(bytes, after_open, image_bytes) {
            result.push_str(func_name);
            i = after_func;
            continue;
        }

        let after_image = after_open + image_bytes.len();
        let Some(close_paren) = find_matching_paren(bytes, open_paren) else {
            // Malformed code, just copy as-is
            result.push_str(func_name);
            i = after_func;
            continue;
        };

        let after_image_ws = skip_whitespace(bytes, after_image);
        match expansion {
            Expansion::OneArg(expand) => {
                if after_image_ws == close_paren {
                    result.push_str(&expand(image_name));
                    i = close_paren + 1;
                } else {
                    result.push_str(func_name);
                    i = after_func;
                }
            }
            Expansion::TwoArg(expand) => {
                if after_image_ws < close_paren && bytes[after_image_ws] == b',' {
                    let coord_start = after_image_ws + 1;
                    let coord = code[coord_start..close_paren].trim();
                    result.push_str(&expand(image_name, coord));
                    i = close_paren + 1;
                } else {
                    result.push_str(func_name);
                    i = after_func;
                }
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_v2(code: &str, image_names: &[&str]) -> String {
        let names: Vec<String> = image_names.iter().map(|s| s.to_string()).collect();
        expand_isf_image_calls(code, &names).unwrap()
    }

    fn expand_v2_raw(code: &str, image_names: &[&str]) -> Result<String> {
        let names: Vec<String> = image_names.iter().map(|s| s.to_string()).collect();
        expand_isf_image_calls(code, &names)
    }

    #[test]
    fn expand_img_norm_pixel() {
        assert_eq!(
            expand_v2("IMG_NORM_PIXEL(img, uv)", &["img"]),
            "_coollab_img_norm_pixel_img(uv)"
        );
    }

    #[test]
    fn expand_img_pixel() {
        assert_eq!(
            expand_v2("IMG_PIXEL(img, gl_FragCoord.xy)", &["img"]),
            "_coollab_img_pixel_img(gl_FragCoord.xy)"
        );
    }

    #[test]
    fn expand_img_this_pixel() {
        assert_eq!(
            expand_v2("IMG_THIS_PIXEL(img)", &["img"]),
            "_coollab_img_norm_pixel_img(isf_FragNormCoord)"
        );
    }

    #[test]
    fn expand_img_norm_this_pixel() {
        assert_eq!(
            expand_v2("IMG_NORM_THIS_PIXEL(img)", &["img"]),
            "_coollab_img_norm_pixel_img(isf_FragNormCoord)"
        );
    }

    #[test]
    fn expand_img_this_norm_pixel() {
        assert_eq!(
            expand_v2("IMG_THIS_NORM_PIXEL(img)", &["img"]),
            "_coollab_img_norm_pixel_img(isf_FragNormCoord)"
        );
    }

    #[test]
    fn expand_img_size_v2() {
        assert_eq!(expand_v2("IMG_SIZE(img)", &["img"]), "imgCoollabSize");
    }

    #[test]
    fn expand_texture_direct_call() {
        // texture(imageName, coord) -> sampler alias + Y-flip
        assert_eq!(
            expand_v2("texture(iChannel0, uv)", &["iChannel0"]),
            "texture(sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler), _coollab_flip_y(uv))"
        );
    }

    #[test]
    fn expand_texture_does_not_match_sampler2d() {
        // texture(sampler2D(...), ...) should NOT be expanded since sampler2D is not an image name.
        // It gets a Y-flip but no sampler alias (no image name in the args).
        assert_eq!(
            expand_v2("texture(sampler2D(tex, samp), uv)", &["img"]),
            "texture(sampler2D(tex, samp), _coollab_flip_y(uv))"
        );
    }

    #[test]
    fn expand_nested_parens_in_coord() {
        assert_eq!(
            expand_v2("IMG_NORM_PIXEL(img, vec2(a, b))", &["img"]),
            "_coollab_img_norm_pixel_img(vec2(a, b))"
        );
    }

    #[test]
    fn expand_deeply_nested_parens() {
        assert_eq!(
            expand_v2("IMG_PIXEL(img, foo(bar(x, y), z))", &["img"]),
            "_coollab_img_pixel_img(foo(bar(x, y), z))"
        );
    }

    #[test]
    fn expand_multiple_calls_on_same_line() {
        assert_eq!(
            expand_v2(
                "mix(IMG_NORM_PIXEL(a, uv1), IMG_NORM_PIXEL(b, uv2), 0.5)",
                &["a", "b"]
            ),
            "mix(_coollab_img_norm_pixel_a(uv1), _coollab_img_norm_pixel_b(uv2), 0.5)"
        );
    }

    #[test]
    fn expand_multiple_images() {
        assert_eq!(
            expand_v2(
                "IMG_THIS_PIXEL(inputImage) + IMG_PIXEL(feedbackBuffer, loc)",
                &["inputImage", "feedbackBuffer"]
            ),
            "_coollab_img_norm_pixel_inputImage(isf_FragNormCoord) + _coollab_img_pixel_feedbackBuffer(loc)"
        );
    }

    #[test]
    fn expand_unknown_image_name_gives_error() {
        let result = expand_v2_raw("IMG_NORM_PIXEL(unknown, uv)", &["img"]);
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("unknown"),
            "Error should mention the unknown name: {err}"
        );
        assert!(
            err.contains("img"),
            "Error should list available images: {err}"
        );
    }

    #[test]
    fn expand_partial_image_name_gives_error() {
        // "img" should not match "imgExtra", so imgExtra stays unexpanded and triggers an error
        let result = expand_v2_raw("IMG_THIS_PIXEL(imgExtra)", &["img"]);
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("imgExtra"),
            "Error should mention the unknown name: {err}"
        );
    }

    #[test]
    fn expand_preserves_surrounding_code() {
        assert_eq!(
            expand_v2("vec4 c = IMG_THIS_PIXEL(img); gl_FragColor = c;", &["img"]),
            "vec4 c = _coollab_img_norm_pixel_img(isf_FragNormCoord); gl_FragColor = c;"
        );
    }

    #[test]
    fn expand_whitespace_tolerance() {
        assert_eq!(
            expand_v2("IMG_NORM_PIXEL( img , uv )", &["img"]),
            "_coollab_img_norm_pixel_img(uv)"
        );
    }

    #[test]
    fn expand_no_images_returns_unchanged() {
        let code = "IMG_NORM_PIXEL(img, uv)";
        assert_eq!(expand_v2(code, &[]), code);
    }

    #[test]
    fn expand_texture2d_direct_call() {
        // texture2D with image name -> sampler alias + Y-flip
        assert_eq!(
            expand_v2("texture2D(iChannel0, p / iResolution.xy)", &["iChannel0"]),
            "texture2D(sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler), _coollab_flip_y(p / iResolution.xy))"
        );
    }

    #[test]
    fn expand_texture2d_rect_uses_pixel_coords() {
        // texture2DRect uses pixel coordinates -> _coollab_img_pixel_
        assert_eq!(
            expand_v2("texture2DRect(img, pixelCoord)", &["img"]),
            "_coollab_img_pixel_img(pixelCoord)"
        );
    }

    #[test]
    fn expand_texture2d_rect_does_not_match_texture2d() {
        // texture2DRect should not be partially matched by texture2D
        assert_eq!(
            expand_v2("texture2DRect(img, coord)", &["img"]),
            "_coollab_img_pixel_img(coord)"
        );
    }

    #[test]
    fn expand_texture2d_and_texture2d_rect_coexist() {
        // texture2D gets sampler alias + Y-flip; texture2DRect still uses per-image pixel helper
        assert_eq!(
            expand_v2(
                "texture2D(img, normCoord) + texture2DRect(img, pixelCoord)",
                &["img"]
            ),
            "texture2D(sampler2D(imgCoollabTexture, imgCoollabSampler), _coollab_flip_y(normCoord)) + _coollab_img_pixel_img(pixelCoord)"
        );
    }

    #[test]
    fn expand_texture2d_unknown_name_not_an_error() {
        // texture2D with a non-image first arg is valid - could be a function parameter
        let result = expand_v2_raw("texture2D(typo, uv)", &["img"]);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "texture2D(typo, _coollab_flip_y(uv))");
    }

    #[test]
    fn expand_texture2d_rect_unknown_image_gives_error() {
        let result = expand_v2_raw("texture2DRect(badName, coord)", &["img"]);
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("badName"),
            "Error should mention the unknown name: {err}"
        );
    }

    #[test]
    fn expand_texture_unknown_name_not_an_error() {
        // texture with a non-image first arg is valid - could be a function parameter
        let result = expand_v2_raw("texture(typo, uv)", &["img"]);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "texture(typo, _coollab_flip_y(uv))");
    }

    #[test]
    fn expand_texture2d_with_bias_forwards_bias() {
        // texture2D with a third LOD bias argument - bias is preserved, coord gets Y-flip
        assert_eq!(
            expand_v2("texture2D(iChannel0, uv, -10.0)", &["iChannel0"]),
            "texture2D(sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler), _coollab_flip_y(uv), -10.0)"
        );
    }

    #[test]
    fn expand_texture2d_with_bias_complex_coord() {
        // Complex coordinate expression with nested parens + bias
        assert_eq!(
            expand_v2(
                "texture2D(iChannel0, .5+(vec2(x))/RENDERSIZE.x*SAMPLERADIUS, RENDERSIZE.y)",
                &["iChannel0"]
            ),
            "texture2D(sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler), _coollab_flip_y(.5+(vec2(x))/RENDERSIZE.x*SAMPLERADIUS), RENDERSIZE.y)"
        );
    }

    #[test]
    fn expand_texture_with_bias_forwards_bias() {
        assert_eq!(
            expand_v2("texture(img, uv, 2.0)", &["img"]),
            "texture(sampler2D(imgCoollabTexture, imgCoollabSampler), _coollab_flip_y(uv), 2.0)"
        );
    }

    #[test]
    fn expand_texture_sampler2d_not_an_error() {
        // texture(sampler2D(...), uv) is valid - the sampler might come from a function parameter.
        let result = expand_v2_raw("texture(sampler2D(tex, samp), uv)", &["img"]);
        assert!(result.is_ok());
    }

    #[test]
    fn expand_img_size_in_expression() {
        assert_eq!(
            expand_v2("vec2 s = IMG_SIZE(img) / vec2(1000, 562);", &["img"]),
            "vec2 s = imgCoollabSize / vec2(1000, 562);"
        );
    }

    #[test]
    fn expand_img_rect_swizzle_zw() {
        assert_eq!(
            expand_v2("_inputImage_imgRect.zw * uv", &["inputImage"]),
            "vec4(0.0, 0.0, inputImageCoollabSize).zw * uv"
        );
    }

    #[test]
    fn expand_img_rect_single_component() {
        assert_eq!(
            expand_v2("_img_imgRect.z / 2.0", &["img"]),
            "vec4(0.0, 0.0, imgCoollabSize).z / 2.0"
        );
    }

    #[test]
    fn expand_img_rect_multiple_images() {
        assert_eq!(
            expand_v2(
                "_inputImage_imgRect.zw + _maskImage_imgRect.zw",
                &["inputImage", "maskImage"]
            ),
            "vec4(0.0, 0.0, inputImageCoollabSize).zw + vec4(0.0, 0.0, maskImageCoollabSize).zw"
        );
    }

    #[test]
    fn expand_user_defined_texture_function_not_flagged() {
        // User defines their own texture() and calls it - should not error
        let code = "vec4 texture(vec2 p) { return vec4(p, 0., 1.); }\nvec4 c = texture(uv);";
        let result = expand_v2_raw(code, &["startImage"]);
        assert!(
            result.is_ok(),
            "User-defined texture() should not be flagged: {}",
            result.unwrap_err()
        );
    }

    #[test]
    fn expand_user_defined_texture_still_expands_image_calls() {
        // User defines texture() but also uses IMG_NORM_PIXEL - both should work
        let code = "vec4 texture(vec2 p) { return IMG_NORM_PIXEL(img, p); }\nvec4 c = texture(uv);";
        let result = expand_v2_raw(code, &["img"]);
        assert!(result.is_ok(), "{}", result.unwrap_err());
        let expanded = result.unwrap();
        assert!(expanded.contains("_coollab_img_norm_pixel_img(p)"));
    }

    #[test]
    fn expand_isf_image_functions_still_flagged_with_user_defined_texture() {
        // IMG_NORM_PIXEL with unknown image should still error even if user defines texture()
        let code = "vec4 texture(vec2 p) { return vec4(0.); }\nIMG_NORM_PIXEL(unknown, uv)";
        let result = expand_v2_raw(code, &["img"]);
        assert!(result.is_err());
    }

    #[test]
    fn expand_user_defined_texture_with_image_expansion() {
        // texture(imageName, coord) gets sampler alias + Y-flip even when user also defines texture(vec2)
        let code = "vec4 texture(vec2 p) { return vec4(p, 0., 1.); }\nvec4 c = texture(img, uv);";
        let result = expand_v2_raw(code, &["img"]);
        assert!(result.is_ok(), "{}", result.unwrap_err());
        let expanded = result.unwrap();
        assert!(expanded.contains(
            "texture(sampler2D(imgCoollabTexture, imgCoollabSampler), _coollab_flip_y(uv))"
        ));
    }
}
