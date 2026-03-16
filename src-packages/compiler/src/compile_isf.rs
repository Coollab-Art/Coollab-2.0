use super::isf;
use crate::error::*;
use crate::glsl_to_naga_module::{glsl_to_naga_module, naga_module_to_wgsl};
use runtime_desc::prelude::*;
use runtime_desc::print_runtime_graph_desc::print_runtime_graph_desc;
use runtime_desc::wgpu;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use tracing::instrument;
use variables::prelude::*;

#[instrument(skip(set_variable))]
pub fn compile_isf<'a>(
    path_to_folder_containing_node: Option<&'a Path>,
    node_content: &'a str,
    isf_name: &str,
    vertex_shader_code: Option<&str>,
    fallback_image_path: &Path,
    set_variable: impl Fn(/*variable_id: */ String, Variable),
) -> Result<(RuntimeGraphDesc, RuntimeNodeId)> {
    let isf = isf::parse_isf(node_content)?;
    let mut rtgraph_builder = RuntimeGraphDescBuilder::default();

    // Check for a custom vertex shader (.vs file with the same base name)
    let base_name = isf_name.strip_suffix(".fs").unwrap_or(isf_name);
    let raw_custom_vertex_code = if let Some(code) = vertex_shader_code {
        Some(code.to_owned())
    } else if let Some(folder) = path_to_folder_containing_node {
        let vertex_shader_path = folder.join(format!("{base_name}.vs"));
        if vertex_shader_path.exists() {
            Some(std::fs::read_to_string(&vertex_shader_path).map_err(|e| {
                format!(
                    "Failed to read vertex shader '{}': {e}",
                    vertex_shader_path.display()
                )
            })?)
        } else {
            None
        }
    } else {
        None
    };

    // Strip comments early: comments can contain non-ASCII characters (e.g. en-dash)
    // that would be corrupted by byte-level text processing functions (replace_keyword,
    // expand_single_pattern), causing exponential string growth.
    // See `Early Comment Stripping.md`
    let fragment_code = strip_glsl_comments(isf.code);
    let custom_vertex_code = raw_custom_vertex_code.map(|code| strip_glsl_comments(&code));

    // Check for non-ASCII early, right after stripping comments: byte-level text functions
    // (replace_keyword, expand_single_pattern) would corrupt non-ASCII bytes before we
    // could report a nice error.
    check_for_non_ascii(&fragment_code, "fragment")?;
    if let Some(vertex_code) = &custom_vertex_code {
        check_for_non_ascii(vertex_code, "vertex")?;
    }

    // Convert vv_ prefixes to isf_ — some v2 shaders in the wild still use v1 naming.
    // See `ISF Version Support.md`
    let fragment_code = isf_v1_to_v2_compat(&fragment_code);
    let custom_vertex_code = custom_vertex_code.map(|code| isf_v1_to_v2_compat(&code));

    // Strip bare `uniform` declarations (e.g. `uniform vec4 MOUSE;`).
    // naga rejects bare uniforms without layout(binding=X). ISF shaders sometimes
    // declare them but nothing is ever passed to them, so we replace with plain globals.
    // See `Bare Uniform Stripping.md`
    let fragment_code = strip_bare_uniforms(&fragment_code);
    let custom_vertex_code = custom_vertex_code.map(|code| strip_bare_uniforms(&code));

    // Detect varyings in fragment code without a corresponding .vs file.
    // Check for both `varying` (old GLSL) and `in type name;` declarations (modern GLSL).
    if custom_vertex_code.is_none() && has_varying_declarations(&fragment_code) {
        return Err(format!(
            "This ISF shader uses varying variables but no vertex shader file ('{base_name}.vs') was found alongside it. ISF shaders that use varyings require a corresponding .vs file."
        ).into());
    }

    let passes = determine_passes(&isf);
    let named_buffers = collect_named_buffers(isf_name, &passes, &mut rtgraph_builder);

    let (code_builder, mut uniforms, shared_image_entries, has_ubo) = build_shader_code(
        &isf,
        &fragment_code,
        path_to_folder_containing_node,
        fallback_image_path,
        custom_vertex_code.as_deref(),
        &named_buffers,
        &mut rtgraph_builder,
        &set_variable,
    )?;

    let shader_code = code_builder.build(&fragment_code, custom_vertex_code.as_deref())?;
    // println!("{}", shader_code.fragment); // TODO print shader code only when there is a compilation error of the shader

    // Build mapping from ISF expression name (NAME) to blackboard variable ID.
    // Currently these are the same, but may diverge in the future.
    // TODO should be built as we build the VariableDesc, to avoid duplicating the logic of what the id of the variable is
    let var_name_in_code_to_var_id: HashMap<String, String> = isf
        .meta
        .INPUTS
        .iter()
        .map(|input| (input.NAME.clone(), input.NAME.clone()))
        .collect();

    let compiled_passes = compile_passes(&shader_code, passes.len())?;
    let ubo_node_id = if has_ubo {
        Some(create_ubo_node(
            isf_name,
            &compiled_passes.fragment_modules[0],
            &mut uniforms,
            &mut rtgraph_builder,
        ))
    } else {
        None
    };
    let render_size_ubo_nodes = create_render_size_ubo_nodes(
        isf_name,
        &passes,
        &var_name_in_code_to_var_id,
        &mut rtgraph_builder,
    );
    // Build bind group layouts:
    // Group 0 (shared): main UBO (if any) + imported/input images
    // Group 1 (per-pass): RENDERSIZE UBO + named buffer textures
    let mut shared_layout_entries = Vec::new();
    if has_ubo {
        shared_layout_entries.push(BindGroupLayoutEntryDesc::UniformBuffer);
    }
    for _ in &shared_image_entries {
        shared_layout_entries.push(BindGroupLayoutEntryDesc::Texture2D);
    }
    let mut per_pass_layout_entries = vec![BindGroupLayoutEntryDesc::UniformBuffer];
    for _ in &named_buffers {
        per_pass_layout_entries.push(BindGroupLayoutEntryDesc::Texture2D);
    }
    let bind_group_layouts = vec![
        BindGroupLayoutDesc {
            entries: shared_layout_entries,
        },
        BindGroupLayoutDesc {
            entries: per_pass_layout_entries,
        },
    ];

    let output_node_id = create_pass_nodes(
        isf_name,
        &passes,
        compiled_passes,
        shader_code.vertex_count,
        &named_buffers,
        &shared_image_entries,
        &bind_group_layouts,
        ubo_node_id.as_ref(),
        &render_size_ubo_nodes,
        &var_name_in_code_to_var_id,
        &mut rtgraph_builder,
    )?;

    let graph = rtgraph_builder.build();
    print_runtime_graph_desc(&graph, &output_node_id); // TODO debug option to choose if we show it or not
    Ok((graph, output_node_id))
}

fn determine_passes(isf: &isf::Isf) -> Vec<isf::Pass> {
    match &isf.meta.PASSES {
        Some(passes) if !passes.is_empty() => passes.clone(),
        _ => vec![isf::Pass::default()],
    }
}

struct NamedBuffer {
    name: String,
    format: wgpu::TextureFormat,
    persistent_resource_id: Option<ResourceId>, // Will be None for transient buffers
    has_custom_size: bool,
}

fn has_custom_size(pass: &isf::Pass) -> bool {
    pass.WIDTH
        .as_ref()
        .is_some_and(|width| width.trim() != "$WIDTH")
        || pass
            .HEIGHT
            .as_ref()
            .is_some_and(|height| height.trim() != "$HEIGHT")
}

fn pass_output_format(pass: &isf::Pass) -> wgpu::TextureFormat {
    if pass.FLOAT == Some(true) {
        wgpu::TextureFormat::Rgba32Float
    } else if pass.PERSISTENT == Some(true) {
        // Persistent buffers accumulate values across frames, so they need higher
        // precision to avoid rounding errors (e.g. trails that never fully fade).
        wgpu::TextureFormat::Rgba16Float
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

fn collect_named_buffers(
    isf_name: &str,
    passes: &[isf::Pass],
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            let format = pass_output_format(pass);
            let persistent_resource_id = if pass.PERSISTENT == Some(true) {
                Some(rtgraph_builder.add_resource(ResourceDesc::PingPongTexture(
                    PingPongTextureDesc {
                        label: Some(format!("{target} ({isf_name})")),
                        format,
                    },
                )))
            } else {
                None
            };
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                format,
                persistent_resource_id,
                has_custom_size: has_custom_size(pass),
            });
        }
    }
    named_buffers
}

fn build_shader_code(
    isf: &isf::Isf,
    fragment_code: &str,
    path_to_folder_containing_node: Option<&Path>,
    fallback_image_path: &Path,
    custom_vertex_code: Option<&str>,
    named_buffers: &[NamedBuffer],
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
    set_variable: &impl Fn(String, Variable),
) -> Result<(
    ShaderCodeBuilder,
    Vec<UniformDesc>,
    Vec<BindGroupEntryDesc>,
    bool, /* has_ubo */
)> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = Vec::<UniformDesc>::new();
    let mut shared_image_entries = Vec::<BindGroupEntryDesc>::new();

    // Only add built-in uniforms that the shader actually uses.
    // This avoids unnecessary cache invalidation (e.g. TIME changes every frame,
    // so a shader that doesn't use it shouldn't re-render every frame).
    // NB: the shader code has already been stripped of all comments, so any keyword we see is actually used
    let combined_code = {
        let mut code = fragment_code.to_owned();
        if let Some(vertex_code) = custom_vertex_code {
            code.push('\n');
            code.push_str(vertex_code);
        }
        code
    };

    // TIMEDELTA, DATE, FRAMEINDEX and IMG_SIZE were introduced in the ISF v2 spec, but the official
    // implementation (VVISFKit) defines them for v1 too, so we do the same. See `ISF Version Support.md`
    if contains_keyword(&combined_code, "TIMEDELTA") {
        add_builtin_uniform(
            &mut code_builder,
            &mut uniforms,
            "float",
            "TIMEDELTA",
            UniformSourceDesc::RuntimeInternalVariable {
                id: "delta_time".to_owned(),
            },
        );
    }
    if contains_keyword(&combined_code, "FRAMEINDEX") {
        add_builtin_uniform(
            &mut code_builder,
            &mut uniforms,
            "int",
            "FRAMEINDEX",
            UniformSourceDesc::RuntimeInternalVariable {
                id: "frame_index".to_owned(),
            },
        );
    }
    if contains_keyword(&combined_code, "TIME") {
        add_builtin_uniform(
            &mut code_builder,
            &mut uniforms,
            "float",
            "TIME",
            UniformSourceDesc::BlackboardVariable {
                id: "/Coollab/time".to_owned(),
            },
        );
    }
    if contains_keyword(&combined_code, "DATE") {
        add_builtin_uniform(
            &mut code_builder,
            &mut uniforms,
            "vec4",
            "DATE",
            UniformSourceDesc::BlackboardVariable {
                id: "/Coollab/date".to_owned(),
            },
        );
    }

    // ISF variable inputs (non-image): process first so we know if UBO will have fields
    for input in isf.meta.INPUTS.iter() {
        if !matches!(input.metadata, super::isf::Metadata::Image {}) {
            add_blackboard_variable(&mut code_builder, input, &mut uniforms, set_variable);
        }
    }

    // Now we know if the UBO has fields (built-in uniforms + variable inputs are done)
    let has_ubo = !uniforms.is_empty();
    let mut shared_next_binding = if has_ubo { 1u32 } else { 0u32 };

    // ISF image inputs
    for input in isf.meta.INPUTS.iter() {
        if matches!(input.metadata, super::isf::Metadata::Image {}) {
            // TODO should be adding a texture 2D from a RuntimeNode instead of loading a placeholder image
            // TODO display error to isf dev if "path" is an absolute path
            let abs_path = match path_to_folder_containing_node {
                Some(folder) => folder
                    .join(Path::new("../test_image.png"))
                    .canonicalize()
                    .map_err(|e| format!("INPUT image '{}': failed to resolve placeholder image '../test_image.png' relative to '{}': {e}", input.NAME, folder.display()))?,
                None => fallback_image_path.to_path_buf(),
            };
            add_image_node(
                &mut code_builder,
                &input.NAME,
                format!("INPUT image '{}'", input.NAME),
                abs_path,
                0,
                &mut shared_next_binding,
                &mut shared_image_entries,
                rtgraph_builder,
            );
        }
    }

    // IMPORTED images
    if let Some(imported) = &isf.meta.IMPORTED {
        for kv in imported {
            // TODO display error to isf dev if "path" is an absolute path
            let abs_path = match path_to_folder_containing_node {
                Some(folder) => folder
                    .join(Path::new(&kv.1.PATH))
                    .canonicalize()
                    .map_err(|e| {
                        format!(
                            "IMPORTED image '{}': file '{}' not found relative to '{}': {e}",
                            kv.0,
                            kv.1.PATH,
                            folder.display()
                        )
                    })?,
                None => fallback_image_path.to_path_buf(),
            };
            add_image_node(
                &mut code_builder,
                kv.0,
                format!("IMPORTED image '{}'", kv.0),
                abs_path,
                0,
                &mut shared_next_binding,
                &mut shared_image_entries,
                rtgraph_builder,
            );
        }
    }

    // Named buffer texture declarations (group 1, binding starts at 1 after RENDERSIZE UBO at binding 0)
    let mut per_pass_next_binding = 1u32;
    for buffer in named_buffers {
        code_builder.add_texture_2d(&buffer.name, 1, per_pass_next_binding);
        per_pass_next_binding += 3;
    }

    Ok((code_builder, uniforms, shared_image_entries, has_ubo))
}

// We use a trick explained here https://stackoverflow.com/a/59739538
// to draw fullscreen with a single triangle.
// This is supposed to be more efficient than two triangles
const DEFAULT_VERTEX_SHADER: &str = r"
layout(location = 0) out vec2 isf_FragNormCoord;

void main() {
    const vec2 _isf_positions[3] = vec2[3](vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    vec2 _isf_pos = _isf_positions[gl_VertexIndex];
    gl_Position = vec4(_isf_pos, 0.0, 1.0);
    isf_FragNormCoord = 0.5 * _isf_pos + vec2(0.5); // wgpu clip space is Y-up (like OpenGL), so this directly gives OpenGL convention (Y=0 at bottom).
}
";

const CUSTOM_VERTEX_HEADER: &str = r"
layout(location = 0) out vec2 isf_FragNormCoord;

const vec2 _isf_positions[6] = vec2[6](
    vec2(-1., -1.), vec2(1., -1.), vec2(-1., 1.),
    vec2(1., -1.), vec2(1., 1.), vec2(-1., 1.)
);

// gl_Position is write-only in Vulkan/WGSL, but ISF vertex shaders read it back
// after isf_vertShaderInit() sets it. We use a readable intermediary variable instead.
vec4 _isf_gl_Position;

void isf_vertShaderInit() {
    vec2 _isf_pos = _isf_positions[gl_VertexIndex];
    _isf_gl_Position = vec4(_isf_pos, 0.0, 1.0);
    isf_FragNormCoord = 0.5 * _isf_pos + vec2(0.5); // wgpu clip space is Y-up (like OpenGL), so this directly gives OpenGL convention (Y=0 at bottom).
}
";

fn isf_v1_to_v2_compat(code: &str) -> String {
    let code = replace_keyword(code, "vv_FragNormCoord", "isf_FragNormCoord");
    replace_keyword(&code, "vv_vertShaderInit", "isf_vertShaderInit")
}

/// Apply OpenGL GLSL -> Vulkan GLSL text replacements that naga requires.
/// These can't be #defines because naga's preprocessor chokes on GLSL built-in tokens as replacements.
fn opengl_to_vulkan_compat(code: &str) -> String {
    let code = replace_keyword(code, "texture2D", "texture");
    let code = replace_keyword(&code, "texture2DRect", "texture");
    code
}

fn opengl_to_vulkan_compat_vertex(code: &str) -> String {
    let code = replace_keyword(code, "gl_VertexID", "gl_VertexIndex");
    let code = replace_keyword(&code, "gl_InstanceID", "gl_InstanceIndex");
    code
}

struct BuiltShaderCode {
    fragment: String,
    vertex: String,
    vertex_count: u32,
    has_custom_vertex_shader: bool,
}

struct CompiledPasses {
    fragment_modules: Vec<naga::Module>,
    vertex_modules: Vec<naga::Module>,
}

fn compile_passes(shader_code: &BuiltShaderCode, num_passes: usize) -> Result<CompiledPasses> {
    let fragment_modules = (0..num_passes)
        .map(|pass_index| {
            let mut defines = naga::FastHashMap::default();
            defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
            defines.insert("__VERSION__".to_owned(), "450".to_owned());
            glsl_to_naga_module(&shader_code.fragment, naga::ShaderStage::Fragment, defines)
        })
        .collect::<Result<Vec<_>>>()?;

    let vertex_modules = if shader_code.has_custom_vertex_shader {
        // Custom vertex shader: compile per-pass (may use PASSINDEX)
        (0..num_passes)
            .map(|pass_index| {
                let mut defines = naga::FastHashMap::default();
                defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
                defines.insert("__VERSION__".to_owned(), "450".to_owned());
                glsl_to_naga_module(&shader_code.vertex, naga::ShaderStage::Vertex, defines)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        // Default vertex shader: compile once, clone for each pass
        let module = glsl_to_naga_module(
            &shader_code.vertex,
            naga::ShaderStage::Vertex,
            naga::FastHashMap::default(),
        )?;
        vec![module; num_passes]
    };

    Ok(CompiledPasses {
        fragment_modules,
        vertex_modules,
    })
}

/// Check if the ISF code contains varying declarations, either `varying` keyword (old GLSL)
/// or `in <type> <name>;` declarations (modern GLSL).
fn has_varying_declarations(code: &str) -> bool {
    if contains_keyword(code, "varying") {
        return true;
    }
    code.lines().any(|line| {
        let trimmed = line.trim();
        parse_scalar_varying(trimmed).is_some() || parse_array_varying(trimmed).is_some()
    })
}

/// Check if `keyword` appears as a standalone identifier (not part of a larger word).
pub(crate) fn contains_keyword(code: &str, keyword: &str) -> bool {
    let keyword = keyword.as_bytes();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i + keyword.len() <= bytes.len() {
        if &bytes[i..i + keyword.len()] == keyword {
            let before_ok = i == 0 || !is_word_char(bytes[i - 1]);
            let after_ok =
                i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]);
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Replace all standalone occurrences of `keyword` with `replacement` (word-boundary aware).
// TODO: `bytes[i] as char` corrupts non-ASCII (doubles each byte per pass). Currently safe
// because comments are stripped early, but if we reuse this function outside the ISF pipeline
// we should switch to Vec<u8> as the result buffer to copy raw bytes verbatim.
fn replace_keyword(code: &str, keyword: &str, replacement: &str) -> String {
    let keyword = keyword.as_bytes();
    let bytes = code.as_bytes();
    let mut result = String::with_capacity(code.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + keyword.len() <= bytes.len()
            && &bytes[i..i + keyword.len()] == keyword
            && (i == 0 || !is_word_char(bytes[i - 1]))
            && (i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]))
        {
            result.push_str(replacement);
            i += keyword.len();
        } else {
            result.push(bytes[i] as char);
            i += 1;
        }
    }
    result
}

pub(crate) fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Find the position of the closing `)` that matches the opening `(` at `open_paren`.
/// Returns `None` if no matching paren is found (malformed code).
pub(crate) fn find_matching_paren(bytes: &[u8], open_paren: usize) -> Option<usize> {
    debug_assert_eq!(bytes[open_paren], b'(');
    let mut depth = 1;
    let mut i = open_paren + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Extract the first argument from a comma-separated argument list, respecting nested parentheses.
/// E.g. `"sampler2D(tex, samp), uv"` -> `"sampler2D(tex, samp)"` (not `"sampler2D(tex"`).
fn first_top_level_arg(args: &str) -> &str {
    let bytes = args.as_bytes();
    let mut depth = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => return args[..i].trim(),
            _ => {}
        }
    }
    args.trim()
}

pub(crate) fn skip_whitespace(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Check if `keyword` appears as a standalone word at position `i` in `bytes`.
fn there_is_keyword_at(bytes: &[u8], i: usize, keyword: &[u8]) -> bool {
    i + keyword.len() <= bytes.len()
        && &bytes[i..i + keyword.len()] == keyword
        && (i == 0 || !is_word_char(bytes[i - 1]))
        && (i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]))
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
    /// func_name(imageName) — no coordinate argument
    OneArg(fn(&str) -> String),
    /// func_name(imageName, coord) — with coordinate argument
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
fn expand_isf_image_calls(code: &str, image_names: &[String]) -> Result<String> {
    if image_names.is_empty() {
        return Ok(code.to_owned());
    }

    // Process each function pattern. Order matters: longer prefixes first to avoid
    // substring matches (e.g. IMG_NORM_THIS_PIXEL before IMG_NORM_PIXEL).
    let patterns: &[Pattern] = &[
        // 1-arg patterns (must come before 2-arg ones that share a prefix)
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
        // Direct texture calls — texture2DRect uses pixel coords, texture2D and texture use normalized coords.
        // texture2DRect must come before texture2D (substring match).
        // These are processed before opengl_to_vulkan_compat so we can distinguish them (opengl_to_vulkan_compat would convert all of them to `texture` because the others are not valid in Vulkan glsl)
        Pattern {
            func_name: "texture2DRect",
            expansion: Expansion::TwoArg(|name, coord| {
                format!("_coollab_img_pixel_{name}({coord})")
            }),
        },
        // texture2D and texture are NOT expanded here — they are handled by
        // sampler aliases + inline Y-flip (steps below), which also supports
        // indirect sampler2D usage through function parameters.
    ];

    let mut result = code.to_owned();
    for pattern in patterns {
        for image_name in image_names {
            result =
                expand_single_pattern(&result, pattern.func_name, image_name, &pattern.expansion);
        }
    }

    // ISF provides `_imageName_imgRect` (vec4: origin at .xy, size at .zw).
    // Origin is always (0,0), size comes from the CoollabSize uniform.
    // See `ISF Image Sampling Macro Expansion.md`.
    for image_name in image_names {
        result = replace_keyword(
            &result,
            &format!("_{image_name}_imgRect"),
            &format!("vec4(0.0, 0.0, {image_name}CoollabSize)"),
        );
    }

    // Replace remaining standalone image name references with combined sampler constructors,
    // so that the image name can be passed as a sampler2D value to user-defined functions
    // (e.g. `tex3D(iChannel0, ...)` where tex3D takes a `sampler2D` parameter).
    // See `Sampler Alias and Inline Y-Flip.md`.
    for image_name in image_names {
        result = replace_keyword(
            &result,
            image_name,
            &format!("sampler2D({image_name}CoollabTexture, {image_name}CoollabSampler)"),
        );
    }

    // Flip Y coordinate on all texture2D/texture calls for correct OpenGL -> Vulkan Y convention.
    // This runs after sampler aliases so both direct calls (texture2D(sampler2D(...), coord))
    // and indirect calls through function parameters (texture2D(tex, coord)) get the flip.
    // See `Sampler Alias and Inline Y-Flip.md`.
    for func_name in &["texture2D", "texture"] {
        result = flip_y_in_texture_calls(&result, func_name);
    }

    // Check for unexpanded ISF image calls — these indicate a reference to a nonexistent image
    check_unexpanded_image_calls(&result, image_names)?;

    Ok(result)
}

/// GLSL only allows ASCII characters. Non-ASCII (e.g. smart quotes, accented letters)
/// would cause confusing errors from naga, so we detect them early with a clear message.
/// Should be called on comment-stripped code, since comments can legitimately contain non-ASCII.
fn check_for_non_ascii(code: &str, shader_kind: &str) -> Result<()> {
    for line in code.lines() {
        if let Some(col) = line.bytes().position(|b| !b.is_ascii()) {
            let char = line[col..].chars().next().unwrap();
            return Err(format!(
                "Non-ASCII character '{char}' (U+{:04X}) in {shader_kind} shader. GLSL only supports ASCII.",
                char as u32,
            ).into());
        }
    }
    Ok(())
}

/// After expansion, any remaining ISF image function calls indicate a problem —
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
    // so remaining calls indicate an unknown image — same as ISF image functions.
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
// TODO: same `bytes[i] as char` issue as replace_keyword — switch to Vec<u8> if reused outside ISF.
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

/// Flip the Y coordinate in all `func_name(sampler, coord)` calls by wrapping the
/// second argument with `_coollab_flip_y(coord)`. This handles both direct sampler
/// references and indirect usage through function parameters.
///
/// Calls with 3+ args (e.g. with LOD bias) get the same treatment on the second arg.
// TODO: same `bytes[i] as char` issue as replace_keyword.
fn flip_y_in_texture_calls(code: &str, func_name: &str) -> String {
    let bytes = code.as_bytes();
    let func_bytes = func_name.as_bytes();
    let mut result = String::with_capacity(code.len());
    let mut i = 0;

    while i < bytes.len() {
        if !there_is_keyword_at(bytes, i, func_bytes) {
            result.push(bytes[i] as char);
            i += 1;
            continue;
        }

        let after_func = i + func_bytes.len();
        let after_ws = skip_whitespace(bytes, after_func);

        if after_ws >= bytes.len() || bytes[after_ws] != b'(' {
            result.push_str(func_name);
            i = after_func;
            continue;
        }

        let open_paren = after_ws;
        let Some(close_paren) = find_matching_paren(bytes, open_paren) else {
            result.push_str(func_name);
            i = after_func;
            continue;
        };

        let inner = &code[open_paren + 1..close_paren];

        // Find the first top-level comma (separating sampler from coord)
        let Some(first_comma) = find_top_level_comma(inner.as_bytes()) else {
            // Single-arg call (shouldn't happen for texture, but copy as-is)
            result.push_str(&code[i..close_paren + 1]);
            i = close_paren + 1;
            continue;
        };

        let first_arg = &inner[..first_comma];
        let rest = &inner[first_comma + 1..];

        // Find the second top-level comma (separating coord from optional bias/extra args)
        let coord_and_rest = match find_top_level_comma(rest.as_bytes()) {
            Some(second_comma) => {
                let coord = rest[..second_comma].trim();
                let extra = &rest[second_comma..]; // includes the comma
                format!("_coollab_flip_y({coord}){extra}")
            }
            None => {
                let coord = rest.trim();
                format!("_coollab_flip_y({coord})")
            }
        };

        result.push_str(func_name);
        result.push('(');
        result.push_str(first_arg);
        result.push_str(", ");
        result.push_str(&coord_and_rest);
        result.push(')');
        i = close_paren + 1;
    }

    result
}

/// Find the position of the first top-level comma in a byte slice,
/// respecting nested parentheses.
fn find_top_level_comma(bytes: &[u8]) -> Option<usize> {
    let mut depth = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Remove all GLSL comments (`// ...` and `/* ... */`) from the source code.
/// This is used to avoid false positives when checking if a keyword is actually used
/// (as opposed to just mentioned in a comment).
fn strip_glsl_comments(code: &str) -> String {
    let bytes = code.as_bytes();
    // Use Vec<u8> instead of String to copy non-ASCII bytes verbatim.
    // Using `String::push(bytes[i] as char)` would reinterpret each byte as a Unicode
    // code point, re-encoding it as a longer UTF-8 sequence (e.g. 0xE2 -> U+00E2 -> 2 bytes).
    // This matters because check_for_non_ascii() runs after this and needs the original bytes
    // to display the correct character in its error message.
    let mut result = Vec::with_capacity(code.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            // Line comment: skip until end of line
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            // Block comment: skip until */
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2; // Skip the closing */
        } else {
            result.push(bytes[i]);
            i += 1;
        }
    }
    // SAFETY: input is valid UTF-8, we only remove complete comment spans (delimited by ASCII
    // tokens), and copy all other bytes verbatim, so the result is still valid UTF-8.
    String::from_utf8(result)
        .expect("stripping comments from valid UTF-8 should produce valid UTF-8")
}

/// Strip bare `uniform` variable declarations (e.g. `uniform vec4 MOUSE;`) by removing
/// the `uniform` keyword, turning them into plain global variables (zero-initialized by default in GLSL).
/// naga rejects bare uniforms without `layout(binding=X)`. ISF shaders sometimes declare them
/// but the official implementation never passes data to them, so they always stay at zero.
/// Does NOT strip uniform blocks (`uniform Name { ... };`).
/// Handles declarations split across multiple lines (e.g. `uniform vec4\n    MOUSE;`).
/// See `Bare Uniform Stripping.md`
fn strip_bare_uniforms(code: &str) -> String {
    let mut result = String::with_capacity(code.len());
    // When a `uniform` line doesn't end with `;`, we accumulate the original lines
    // and a joined version to decide later whether it's a bare uniform or a block.
    let mut pending_original_lines: Vec<&str> = Vec::new();
    let mut pending_joined = String::new();
    let mut pending_leading_whitespace = "";
    for (i, line) in code.lines().enumerate() {
        if i > 0 && pending_original_lines.is_empty() {
            result.push('\n');
        }
        let trimmed = line.trim();

        // If we're accumulating a multi-line uniform declaration, append this line
        if !pending_original_lines.is_empty() {
            pending_original_lines.push(line);
            pending_joined.push(' ');
            pending_joined.push_str(trimmed);
            if trimmed.contains('{') || trimmed.contains(';') {
                let is_block = pending_joined.contains('{');
                if is_block {
                    // It's a uniform block — emit original lines unchanged
                    for (j, original_line) in pending_original_lines.iter().enumerate() {
                        if j > 0 {
                            result.push('\n');
                        }
                        result.push_str(original_line);
                    }
                } else {
                    // Bare uniform complete — emit joined without the `uniform` keyword
                    let without_uniform = pending_joined
                        .strip_prefix("uniform")
                        .unwrap_or(&pending_joined);
                    result.push_str(pending_leading_whitespace);
                    result.push_str(without_uniform.trim_start());
                }
                pending_original_lines.clear();
                pending_joined.clear();
            }
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("uniform") {
            // Check word boundary: next char must not be alphanumeric/underscore
            let is_word_boundary = rest
                .chars()
                .next()
                .map_or(false, |c| !c.is_alphanumeric() && c != '_');
            if is_word_boundary && !rest.contains('{') {
                if trimmed.ends_with(';') {
                    // Single-line bare uniform — strip the keyword, preserve leading whitespace
                    let leading_whitespace = &line[..line.len() - line.trim_start().len()];
                    result.push_str(leading_whitespace);
                    result.push_str(rest.trim_start());
                    continue;
                }
                // Starts with `uniform` but no `;` yet — start accumulating
                pending_leading_whitespace = &line[..line.len() - line.trim_start().len()];
                pending_original_lines.push(line);
                pending_joined = trimmed.to_string();
                continue;
            }
        }
        result.push_str(line);
    }
    // If we still have a pending uniform at EOF (no `;` found), emit it unchanged
    for (j, original_line) in pending_original_lines.iter().enumerate() {
        if j > 0 {
            result.push('\n');
        }
        result.push_str(original_line);
    }
    if code.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Returns `(column_type, column_count)` for GLSL matrix types.
/// `matCxR` = C columns of vecR. Each column consumes 1 varying location.
fn matrix_column_info(type_name: &str) -> Option<(&'static str, usize)> {
    match type_name {
        "mat2" | "mat2x2" => Some(("vec2", 2)),
        "mat3" | "mat3x3" => Some(("vec3", 3)),
        "mat4" | "mat4x4" => Some(("vec4", 4)),
        "mat2x3" => Some(("vec3", 2)),
        "mat2x4" => Some(("vec4", 2)),
        "mat3x2" => Some(("vec2", 3)),
        "mat3x4" => Some(("vec4", 3)),
        "mat4x2" => Some(("vec2", 4)),
        "mat4x3" => Some(("vec3", 4)),
        _ => None,
    }
}

struct DecomposedMatrixVarying {
    name: String,
    type_name: String,
    column_count: usize,
}

/// Name of the generated column varying for a decomposed matrix, e.g. `_coollab_rotmat_col0`.
fn matrix_column_varying_name(matrix_name: &str, column_index: usize) -> String {
    format!("_coollab_{matrix_name}_col{column_index}")
}

struct VaryingLocationResult {
    code: String,
    matrix_varyings: Vec<DecomposedMatrixVarying>,
}

/// Assigns explicit locations to all varying declarations (`in`/`out`) (was not required in OpenGL glsl, but we use Vulkan glsl)
/// - Non-array varyings like `in vec2 left_coord;` get `layout(location = N)` prepended.
/// - Array varyings like `in vec2 texOffsets[5];` are flattened into individual variables
///   (`texOffsets_0`, `texOffsets_1`, ...) with explicit locations, and array accesses are rewritten.
/// - Matrix varyings like `in mat2 rotmat;` are decomposed into column vectors
///   (`rotmat_col0`, `rotmat_col1`) with explicit locations and returned in `matrix_varyings`
///   so the caller can generate reconstruction/decomposition code.
/// Lines that already have a `layout(location` are left untouched.
/// Duplicate declarations (e.g. in both `#if`/`#else` branches) get the same locations.
fn assign_varying_locations(code: &str, start_location: u32) -> VaryingLocationResult {
    let mut result = String::with_capacity(code.len() * 2);
    let mut next_location = start_location;
    // Track already-assigned names so that duplicate declarations (e.g. in both #if branches)
    // get the same locations.
    let mut assigned_scalars: HashMap<String, u32> = HashMap::new(); // name -> location
    let mut assigned_arrays: HashMap<String, (String, u32, usize)> = HashMap::new(); // name -> (type, start_loc, count)
    let mut assigned_matrices: HashMap<String, u32> = HashMap::new(); // name -> start_loc
    let mut matrix_varyings: Vec<DecomposedMatrixVarying> = Vec::new();

    for line in code.lines() {
        let trimmed = line.trim();
        if let Some((qualifier, type_name, name, count)) = parse_array_varying(trimmed) {
            // Array varying: flatten into individual variables
            let (_, start_loc, count) = assigned_arrays.entry(name.clone()).or_insert_with(|| {
                let start = next_location;
                next_location += count as u32;
                (type_name.to_owned(), start, count)
            });
            for i in 0..*count {
                result.push_str(&format!(
                    "layout(location = {}) {qualifier} {type_name} {name}_{i};\n",
                    *start_loc + i as u32,
                ));
            }
        } else if let Some((qualifier, type_name, name)) = parse_scalar_varying(trimmed) {
            if let Some((column_type, column_count)) = matrix_column_info(type_name) {
                // Matrix varying: decompose into column vectors
                let start_loc = *assigned_matrices.entry(name.clone()).or_insert_with(|| {
                    let start = next_location;
                    next_location += column_count as u32;
                    matrix_varyings.push(DecomposedMatrixVarying {
                        name: name.clone(),
                        type_name: type_name.to_owned(),
                        column_count,
                    });
                    start
                });
                for i in 0..column_count {
                    let col_name = matrix_column_varying_name(&name, i);
                    result.push_str(&format!(
                        "layout(location = {}) {qualifier} {column_type} {col_name};\n",
                        start_loc + i as u32,
                    ));
                }
            } else {
                // Non-array, non-matrix varying: add explicit location
                let location = *assigned_scalars.entry(name.clone()).or_insert_with(|| {
                    let loc = next_location;
                    next_location += 1;
                    loc
                });
                result.push_str(&format!(
                    "layout(location = {location}) {qualifier} {type_name} {name};\n"
                ));
            }
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }

    // Replace array accesses: NAME[literal] -> NAME_literal
    for (name, (_, _, count)) in &assigned_arrays {
        for i in 0..*count {
            result = result.replace(&format!("{name}[{i}]"), &format!("{name}_{i}"));
        }
    }

    VaryingLocationResult {
        code: result,
        matrix_varyings,
    }
}

/// Generates global variable declarations for decomposed matrix varyings.
/// e.g. `mat2 rotmat;` — the user's code references this name, which is no longer a varying.
fn matrix_global_declarations(matrix_varyings: &[DecomposedMatrixVarying]) -> String {
    let mut result = String::new();
    for m in matrix_varyings {
        result.push_str(&format!("{} {};\n", m.type_name, m.name));
    }
    result
}

/// Generates code to reconstruct matrices from column varyings (for fragment shaders).
/// e.g. `rotmat = mat2(rotmat_col0, rotmat_col1);`
fn matrix_reconstructions(matrix_varyings: &[DecomposedMatrixVarying]) -> String {
    let mut result = String::new();
    for m in matrix_varyings {
        let columns: Vec<String> = (0..m.column_count)
            .map(|i| matrix_column_varying_name(&m.name, i))
            .collect();
        result.push_str(&format!(
            "{name} = {type_name}({columns});\n    ",
            name = m.name,
            type_name = m.type_name,
            columns = columns.join(", "),
        ));
    }
    result
}

/// Generates code to decompose matrices into column varyings (for vertex shaders).
/// e.g. `rotmat_col0 = rotmat[0]; rotmat_col1 = rotmat[1];`
fn matrix_decompositions(matrix_varyings: &[DecomposedMatrixVarying]) -> String {
    let mut result = String::new();
    for m in matrix_varyings {
        for i in 0..m.column_count {
            let col_name = matrix_column_varying_name(&m.name, i);
            result.push_str(&format!("{col_name} = {name}[{i}];\n    ", name = m.name,));
        }
    }
    result
}

/// Parse a line like `in vec2 texOffsets[5];` or `out vec2 texOffsets[5];`.
/// Returns (qualifier, type_name, name, count) if the line is an array varying declaration.
fn parse_array_varying(trimmed_line: &str) -> Option<(&str, &str, String, usize)> {
    let mut tokens = trimmed_line.split_whitespace();
    let qualifier = tokens.next()?;
    if qualifier != "in" && qualifier != "out" {
        return None;
    }
    let type_name = tokens.next()?;
    // Join remaining tokens to handle flexible whitespace in "name [ N ] ;"
    let rest: String = tokens.collect();
    let rest = rest.trim_end_matches(';').trim_end();
    let bracket_open = rest.find('[')?;
    let bracket_close = rest.find(']')?;
    if bracket_open >= bracket_close {
        return None;
    }
    let name = &rest[..bracket_open];
    let count: usize = rest[bracket_open + 1..bracket_close].trim().parse().ok()?;
    if count == 0 {
        return None;
    }
    Some((qualifier, type_name, name.to_owned(), count))
}

/// Parse a line like `in vec2 left_coord;` or `out vec2 left_coord;` (non-array varying).
/// Skips lines that already have a `layout(location` prefix.
/// Returns (qualifier, type_name, name) if the line is a non-array varying declaration.
fn parse_scalar_varying(trimmed_line: &str) -> Option<(&str, &str, String)> {
    // Skip lines that already have explicit locations
    if trimmed_line.starts_with("layout(location") || trimmed_line.starts_with("layout (location") {
        return None;
    }
    let mut tokens = trimmed_line.split_whitespace();
    let qualifier = tokens.next()?;
    if qualifier != "in" && qualifier != "out" {
        return None;
    }
    let type_name = tokens.next()?;
    let rest: String = tokens.collect();
    let name = rest.trim_end_matches(';').trim();
    if name.is_empty() || name.contains('[') {
        return None; // Array or incomplete
    }
    // Verify name is a valid identifier
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((qualifier, type_name, name.to_owned()))
}

const UBO_NAME: &str = "_coollab_UniformBufferObject";

fn create_ubo_node(
    isf_name: &str,
    module: &naga::Module,
    uniforms: &mut Vec<UniformDesc>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> RuntimeNodeId {
    let layout = ubo_layout(module, UBO_NAME);
    for i in 0..layout.offsets.len() {
        uniforms[i].offset = layout.offsets[i];
    }
    rtgraph_builder.add(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
        label: Some(format!("Uniforms ({isf_name})")),
        size: layout.size,
        uniforms: std::mem::take(uniforms),
    }))
}

/// Groups passes by their render size expression pair and creates one RENDERSIZE UBO node per distinct pair.
/// Returns a map from expression pair key to the RuntimeNodeId of the RENDERSIZE UBO node.
fn create_render_size_ubo_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    var_name_in_code_to_var_id: &HashMap<String, String>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> HashMap<(Option<String>, Option<String>), RuntimeNodeId> {
    let mut render_size_ubo_nodes: HashMap<(Option<String>, Option<String>), RuntimeNodeId> =
        HashMap::new();

    for pass in passes {
        let key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        if render_size_ubo_nodes.contains_key(&key) {
            continue;
        }

        let render_size_desc = build_render_size_desc(pass, var_name_in_code_to_var_id);
        let label = match (&pass.WIDTH, &pass.HEIGHT) {
            (Some(w), Some(h)) => format!("RENDERSIZE ({w}, {h}) ({isf_name})"),
            _ => format!("RENDERSIZE ({isf_name})"),
        };
        let node_id = rtgraph_builder.add(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
            label: Some(label),
            size: 8,
            uniforms: vec![UniformDesc {
                offset: 0,
                source: UniformSourceDesc::RenderSize(render_size_desc),
            }],
        }));
        render_size_ubo_nodes.insert(key, node_id);
    }

    render_size_ubo_nodes
}

fn build_render_size_desc(
    pass: &isf::Pass,
    var_name_in_code_to_var_id: &HashMap<String, String>,
) -> RenderSizeDesc {
    let mut depends_on_render_size = false;
    let mut referenced_variables = Vec::new();

    // None means "use render_size for that dimension" -> depends on render_size
    if pass.WIDTH.is_none() || pass.HEIGHT.is_none() {
        depends_on_render_size = true;
    }

    for expr in [&pass.WIDTH, &pass.HEIGHT].into_iter().flatten() {
        let (depends, names_in_expression) = extract_variables_used_in_expression(expr);
        if depends {
            depends_on_render_size = true;
        }
        for name_in_expression in names_in_expression {
            if referenced_variables
                .iter()
                .any(|var: &VariableToInject| var.name_in_expression == name_in_expression)
            {
                continue;
            }
            let variable_id = var_name_in_code_to_var_id
                .get(&name_in_expression)
                .cloned()
                .unwrap(); // TODO should return an error: the ISF author used a variable that was not declared in INPUT
            referenced_variables.push(VariableToInject {
                name_in_expression,
                blackboard_id: variable_id,
            });
        }
    }

    RenderSizeDesc {
        width: pass.WIDTH.clone(),
        height: pass.HEIGHT.clone(),
        variables: referenced_variables,
        depends_on_render_size,
    }
}

/// Scans an ISF expression string for `$identifier` patterns and classifies them.
/// Returns (depends_on_render_size, expression_names) where expression_names are the
/// ISF NAMEs referenced via `$` (excluding WIDTH/HEIGHT).
fn extract_variables_used_in_expression(expression: &str) -> (bool, Vec<String>) {
    let mut depends_on_render_size = false;
    let mut names_in_expression = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if !name.is_empty() {
                if name == "WIDTH" || name == "HEIGHT" {
                    depends_on_render_size = true;
                } else if !names_in_expression.contains(&name) {
                    names_in_expression.push(name);
                }
            }
        }
    }
    (depends_on_render_size, names_in_expression)
}

#[allow(clippy::too_many_arguments)]
fn create_pass_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    compiled_passes: CompiledPasses,
    vertex_count: u32,
    named_buffers: &[NamedBuffer],
    shared_image_entries: &[BindGroupEntryDesc],
    bind_group_layouts: &[BindGroupLayoutDesc],
    ubo_node_id: Option<&RuntimeNodeId>,
    render_size_ubo_nodes: &HashMap<(Option<String>, Option<String>), RuntimeNodeId>,
    var_name_in_code_to_var_id: &HashMap<String, String>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> Result<RuntimeNodeId> {
    // Initialize sources: persistent buffers always read from their PingPongRead side.
    // Transient buffers are not inserted yet — they use a Dummy color (magenta) until the pass that writes them.
    let mut named_buffer_sources: HashMap<String, Texture2dSourceDesc> = HashMap::new();
    for buffer in named_buffers {
        if let Some(resource_id) = &buffer.persistent_resource_id {
            named_buffer_sources.insert(
                buffer.name.clone(),
                Texture2dSourceDesc::PingPongRead {
                    resource_id: resource_id.clone(),
                },
            );
        }
    }

    let is_multi_pass = passes.len() > 1;
    let mut output_node_id: Option<RuntimeNodeId> = None;
    for (pass_index, ((pass, fragment_module), vertex_module)) in passes
        .iter()
        .zip(compiled_passes.fragment_modules)
        .zip(compiled_passes.vertex_modules)
        .enumerate()
    {
        // Build 2 bind groups per pass:
        // Group 0 (shared): main UBO (if any) + imported/input images
        let mut shared_entries = Vec::new();
        if let Some(ubo_node_id) = ubo_node_id {
            shared_entries.push(BindGroupEntryDesc::UniformBuffer {
                node_id: ubo_node_id.clone(),
            });
        }
        shared_entries.extend(shared_image_entries.iter().cloned());

        // Group 1 (per-pass): RENDERSIZE UBO + named buffer textures
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        let mut per_pass_entries = vec![BindGroupEntryDesc::UniformBuffer {
            node_id: render_size_ubo_nodes[&render_size_key].clone(),
        }];
        for buffer in named_buffers {
            let source = named_buffer_sources
                .get(&buffer.name)
                .cloned()
                .unwrap_or(Texture2dSourceDesc::rgba(1., 0., 1., 1.));
            // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
            // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
            // need Linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
            let filter = if buffer.persistent_resource_id.is_some() && !buffer.has_custom_size {
                wgpu::FilterMode::Nearest
            } else {
                wgpu::FilterMode::Linear
            };
            per_pass_entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
                source,
                filter,
            }));
        }

        let bind_groups = vec![
            BindGroupDesc {
                entries: shared_entries,
            },
            BindGroupDesc {
                entries: per_pass_entries,
            },
        ];

        // Determine output target, format, and size
        let output_format = match &pass.TARGET {
            Some(target) => {
                named_buffers
                    .iter()
                    .find(|b| b.name == *target)
                    .expect("Named buffer not found")
                    .format
            }
            None => pass_output_format(pass),
        };
        let output_target = match &pass.TARGET {
            Some(target) => match named_buffers
                .iter()
                .find(|b| b.name == *target)
                .expect("Named buffer not found")
                .persistent_resource_id
            {
                Some(ref resource_id) => OutputTargetDesc::PingPongWrite {
                    resource_id: resource_id.clone(),
                },
                None => OutputTargetDesc::TransientTexture,
            },
            None => OutputTargetDesc::TransientTexture,
        };

        // Build output size desc
        let output_size = build_render_size_desc(pass, var_name_in_code_to_var_id);

        // Create the shader node
        let label = if is_multi_pass {
            let target_suffix = pass
                .TARGET
                .as_ref()
                .map(|t| format!(" ({t})"))
                .unwrap_or_default();
            format!("'{isf_name}' Pass {pass_index}{target_suffix}")
        } else {
            format!("'{isf_name}'")
        };
        let node_id = rtgraph_builder.add(RuntimeNodeDesc::RenderPass(RtnRenderPassDesc {
            label: Some(label),
            pipeline: RenderPipelineDesc {
                vertex_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(&vertex_module)?)), // TODO switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere
                vertex_entry_point: Some("main"),
                vertex_count,
                fragment_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(
                    &fragment_module,
                )?)), // TODO switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere// TODO if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                fragment_entry_point: Some("main"),
                bind_group_layouts: bind_group_layouts.to_vec(),
            },
            bind_groups,
            output_target,
            output_format,
            output_size,
        }));

        // Update named buffer sources for subsequent passes.
        // Both persistent and transient buffers use RuntimeNode here to create
        // a dependency edge ensuring correct execution order.
        // See `Persistent Buffer Multipass Ordering.md`
        if let Some(target) = &pass.TARGET {
            named_buffer_sources.insert(
                target.clone(),
                Texture2dSourceDesc::RuntimeNode {
                    id: node_id.clone(),
                },
            );
        }

        output_node_id = Some(node_id);
    }

    let output_node_id = output_node_id.ok_or("ISF must have at least one pass")?;

    // If the output pass has a custom render size, inject a Resize node to guarantee
    // the graph outputs an image at the requested render_size.
    // See `Resize Node in RuntimeGraph.md`
    let last_pass = passes.last().ok_or("ISF must have at least one pass")?;
    let has_custom_output_size = last_pass.WIDTH.is_some() || last_pass.HEIGHT.is_some();
    if has_custom_output_size {
        let resize_node_id = rtgraph_builder.add(RuntimeNodeDesc::ResizeToRenderSize(
            RtnResizeToRenderSizeDesc {
                label: Some(format!("'{isf_name}' Resize to render size")),
                input_node: output_node_id,
                behaviour: ResizeBehaviour {
                    placement: ResizePlacement::Fit,
                    filter: ResizeFilter::Linear,
                },
            },
        ));
        return Ok(resize_node_id);
    }

    Ok(output_node_id)
}

// =====================================================================
// ShaderCodeBuilder
// See `Unnamed UBO for ISF Inputs.md`
// =====================================================================

fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    glsl_type: &str,
    isf_name: &str,
    source: UniformSourceDesc,
) {
    code_builder.add_ubo_fields(&format!("{glsl_type} {isf_name};\n"));
    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source,
    });
}

fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    label: String,
    path: std::path::PathBuf,
    group_index: u32,
    next_binding: &mut u32,
    entries: &mut Vec<BindGroupEntryDesc>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) {
    let node_id = rtgraph_builder.add(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some(label),
        path,
        is_hot_reloaded: false, // TODO should be true? Or configurable? Or hot reloaded if in isf dev mode?
    }));
    entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
        source: Texture2dSourceDesc::RuntimeNode { id: node_id },
        filter: wgpu::FilterMode::Linear,
    }));
    code_builder.add_texture_2d(name, group_index, *next_binding);
    *next_binding += 3;
}

fn add_blackboard_variable(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    uniforms: &mut Vec<UniformDesc>,
    set_variable: &impl Fn(String, Variable),
) {
    let variable_id = input.NAME.clone(); // TODO use the variable LABEL as id instead of the NAME? Makes it nicer for people who want to modify it via OSC if the variable as the same name in the UI and in OSC
    let variable = Variable {
        name: input.LABEL.as_ref().unwrap_or(&input.NAME).clone(),
        content: conv(&input.metadata),
        version: 0,
    };

    // See `Bool Input Global Variable.md`
    let ubo_field_name = if variable.content.is_bool() {
        let prefixed = format!("_coollab_bool_{}", input.NAME);
        code_builder.bool_declarations += &format!("bool {};\n", input.NAME);
        code_builder.bool_initializations +=
            &format!("{name} = ({prefixed} != 0u);\n", name = input.NAME);
        prefixed
    } else {
        input.NAME.clone()
    };
    code_builder.add_ubo_fields(
        format!(
            "{glsl_type} {ubo_field_name};\n",
            glsl_type = variable.content.glsl_type_in_ubo(),
        )
        .as_str(),
    );

    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source: UniformSourceDesc::BlackboardVariable {
            id: variable_id.clone(),
        },
    });

    set_variable(variable_id, variable); // TODO instead of setting the variable immediately, maybe we should return a list of VariableDesc that will then be instantiated by the runtime. This allows Variables to move back to the Runtime, and VariableDesc will be in the RuntimeDesc
}

#[derive(Default)]
struct ShaderCodeBuilder {
    ubo_fields: String,
    texture_declarations: String,
    image_functions: String,
    image_names: Vec<String>,
    bool_declarations: String,    // See `Bool Input Global Variable.md`
    bool_initializations: String, // See `Bool Input Global Variable.md`
}

impl ShaderCodeBuilder {
    fn add_ubo_fields(&mut self, line: &str) {
        self.ubo_fields += line;
    }

    fn add_texture_2d(&mut self, name: &str, group_index: u32, binding_start: u32) {
        let binding_texture = binding_start;
        let binding_sampler = binding_start + 1;
        let binding_size = binding_start + 2;

        self.texture_declarations += &format!(
            r"
layout(set = {group_index}, binding = {binding_texture}) uniform texture2D {name}CoollabTexture;
layout(set = {group_index}, binding = {binding_sampler}) uniform sampler {name}CoollabSampler;
layout(set = {group_index}, binding = {binding_size}) uniform vec2 {name}CoollabSize;"
        );
        // Per-image functions for sampling with Y-flip, with bias overloads for LOD control.
        // ISF coordinates (isf_FragNormCoord, gl_FragCoord after the Y-flip hack) are in
        // OpenGL convention (Y=0 at bottom), but wgpu texture UV has Y=0 at top.
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y));
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y), bias);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize, bias);
}}
"
        );
        self.image_names.push(name.to_owned());
    }

    pub fn build(
        self,
        fragment_code: &str,
        custom_vertex_code: Option<&str>,
    ) -> Result<BuiltShaderCode> {
        let ubo_fields = &self.ubo_fields;
        let texture_declarations = &self.texture_declarations;
        let image_functions = &self.image_functions;

        // Shared preamble: UBO declarations, texture bindings, per-image functions.
        // Used by both fragment and custom vertex shaders.
        // Group 0 (shared): main UBO at binding 0 (if any), imported/input images
        // Group 1 (per-pass): RENDERSIZE UBO at binding 0, named buffer textures at binding 1+
        let ubo_declaration = if self.ubo_fields.is_empty() {
            String::new()
        } else {
            format!(
                r"
layout (set = 0, binding = 0) uniform {UBO_NAME} {{
    {ubo_fields}
}};"
            )
        };
        let bool_declarations = &self.bool_declarations;
        let shared_preamble = format!(
            r"
{ubo_declaration}
layout (set = 1, binding = 0) uniform _coollab_RenderSizeUBO {{
    vec2 RENDERSIZE;
}};
{texture_declarations}
{image_functions}
vec2 _coollab_flip_y(vec2 coord) {{ return vec2(coord.x, 1.0 - coord.y); }}
{bool_declarations}
"
        );

        // Build both shaders, applying OpenGL -> Vulkan GLSL compatibility replacements,
        // flattening array varyings and decomposing matrix varyings (naga doesn't support them).
        let (
            fragment_code,
            fragment_matrix_globals,
            fragment_matrix_reconstructions,
            vertex_code,
            vertex_count,
        ) = match custom_vertex_code {
            Some(vertex_code) => {
                let fragment_code = replace_keyword(fragment_code, "varying", "in");
                let fragment_result = assign_varying_locations(&fragment_code, 1); // location 0 is isf_FragNormCoord
                let fragment_code = fragment_result.code;

                // Generate matrix reconstruction code for fragment shader:
                // - Global declarations replace the removed `in matN name;`
                // - Reconstructions go in the wrapper main() to rebuild the matrix from column varyings
                let fragment_matrix_globals =
                    matrix_global_declarations(&fragment_result.matrix_varyings);
                let fragment_matrix_reconstructions =
                    matrix_reconstructions(&fragment_result.matrix_varyings);

                let vertex_code = replace_keyword(vertex_code, "varying", "out");
                let vertex_result = assign_varying_locations(&vertex_code, 1);
                let vertex_code = vertex_result.code;
                let vertex_code = expand_isf_image_calls(&vertex_code, &self.image_names)?;
                let vertex_code = opengl_to_vulkan_compat(&vertex_code);
                let vertex_code = opengl_to_vulkan_compat_vertex(&vertex_code);
                let vertex_code = crate::reorder_functions::reorder_functions(&vertex_code)?;
                let vertex_code = add_default_returns(&vertex_code); // Must be before strip_dead_code_after_return() because we are inserting dead return code because it's simpler and we know they will be stripped anyways
                let vertex_code = strip_dead_code_after_return(&vertex_code);

                // Split global variable initializers so naga doesn't drop them
                let split = split_global_initializers(&vertex_code);
                let vertex_code = split.code;
                let vertex_global_initializations = split.initializations;

                // Generate matrix decomposition code for vertex shader:
                // - Global declarations replace the removed `out matN name;`
                // - Decompositions go in the wrapper main() to write column varyings from the matrix
                let vertex_matrix_globals =
                    matrix_global_declarations(&vertex_result.matrix_varyings);
                let vertex_matrix_decompositions =
                    matrix_decompositions(&vertex_result.matrix_varyings);

                // gl_Position is write-only in Vulkan/WGSL, but ISF vertex shaders
                // read it back after isf_vertShaderInit() sets it. Redirect all usage
                // to a readable variable, then copy to gl_Position via a wrapper main().
                let vertex_code = replace_keyword(&vertex_code, "gl_Position", "_isf_gl_Position");
                let vertex_code = replace_keyword(&vertex_code, "main", "_isf_user_main");
                let bool_initializations = &self.bool_initializations;
                (
                    fragment_code,
                    fragment_matrix_globals,
                    fragment_matrix_reconstructions,
                    format!(
                        "\
{CUSTOM_VERTEX_HEADER}
{shared_preamble}
{vertex_matrix_globals}
{vertex_code}
void main() {{
    {bool_initializations}
    {vertex_global_initializations}
    _isf_user_main();
    {vertex_matrix_decompositions}
    gl_Position = _isf_gl_Position;
}}
"
                    ),
                    6,
                )
            }
            None => (
                fragment_code.to_owned(),
                String::new(),
                String::new(),
                DEFAULT_VERTEX_SHADER.to_owned(),
                3,
            ),
        };
        let fragment_code = expand_isf_image_calls(&fragment_code, &self.image_names)?;
        let fragment_code = opengl_to_vulkan_compat(&fragment_code);
        let fragment_code = crate::reorder_functions::reorder_functions(&fragment_code)?;
        let fragment_code = add_default_returns(&fragment_code); // Must be before strip_dead_code_after_return() because we are inserting dead return code because it's simpler and we know they will be stripped anyways
        let fragment_code = strip_dead_code_after_return(&fragment_code);

        // Split global variable initializers so naga doesn't drop them
        let split = split_global_initializers(&fragment_code);
        let fragment_code = split.code;
        let fragment_global_initializations = split.initializations;

        // Wrap the user's main() in a wrapper that:
        // - Initializes global variables that had non-const initializers (naga workaround)
        // - Reconstructs matrix varyings from their decomposed column vectors
        let fragment_code = replace_keyword(&fragment_code, "main", "_isf_user_main");
        let bool_initializations = &self.bool_initializations;
        let fragment_code = format!(
            r"
            {fragment_matrix_globals}
{fragment_code}
void main() {{
    {fragment_matrix_reconstructions}
    {bool_initializations}
    {fragment_global_initializations}
    _isf_user_main();
}}"
        );

        // HACK(Jules F) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that ISF shaders expect
        let fragment = format!(
            "\
layout(location = 0) in vec2 isf_FragNormCoord;
out vec4 gl_FragColor;
#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw)
{shared_preamble}
{fragment_code}"
        );

        Ok(BuiltShaderCode {
            fragment,
            vertex: vertex_code,
            vertex_count,
            has_custom_vertex_shader: custom_vertex_code.is_some(),
        })
    }
}

// =====================================================================
// Dead code stripping
// naga rejects unreachable statements after `return` or `discard`
// See `Dead Code Stripping for naga.md`
// =====================================================================

/// State for tracking if/else chains at a given brace depth.
/// Used to detect when all branches of an if/else chain return,
/// making subsequent code dead.
#[derive(Clone, Default)]
struct ChainInfo {
    /// Whether we're currently tracking an if/else chain at this depth.
    active: bool,
    /// True while all branches seen so far in the chain have guaranteed a return.
    all_return: bool,
    /// True if the chain includes an `else` (without else, the chain can't cover all paths).
    has_else: bool,
    /// True after a branch completes (scope closes or braceless body processed),
    /// waiting to see if the next line is `else` to continue the chain.
    awaiting_else: bool,
}

/// Strips statements that appear after an unconditional `return` or `discard` within
/// the same brace-delimited scope. Also detects complete if/else chains where all
/// branches return, and strips dead code after them.
fn strip_dead_code_after_return(code: &str) -> String {
    let mut result = String::with_capacity(code.len());
    let mut brace_depth: i32 = 0;
    // The brace depth at which we saw a return/discard, or None if not in dead code
    let mut dead_since_depth: Option<i32> = None;
    // True when the previous line was a braceless control-flow header (e.g. `if (...)`)
    // meaning the next statement is conditional even without braces
    let mut next_line_is_conditional_body = false;
    // Per-depth if/else chain tracking
    let mut chains: Vec<ChainInfo> = vec![ChainInfo::default(); 16];

    for line in code.lines() {
        let trimmed = line.trim();

        // Count braces to track scope changes, and record the minimum depth reached
        // (needed because `} else if (...) {` dips below the dead depth then rises back)
        let depth_before = brace_depth;
        let mut min_depth = brace_depth;
        for ch in trimmed.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => {
                    brace_depth = (brace_depth - 1).max(0);
                    min_depth = min_depth.min(brace_depth);
                }
                _ => {}
            }
        }

        // When scopes close, finalize any pending if/else chains at the closing depths.
        // This must happen BEFORE scope_returned detection so that chain finalization
        // can set dead_since_depth, which then makes the parent scope see it as "returned".
        if min_depth < depth_before {
            for d in ((min_depth + 1) as usize..=(depth_before as usize)).rev() {
                if d < chains.len() && chains[d].active && chains[d].awaiting_else {
                    if chains[d].all_return && chains[d].has_else {
                        dead_since_depth = Some(d as i32);
                    }
                    chains[d] = ChainInfo::default();
                }
            }
        }

        // Check if a closing scope had a guaranteed return (dead_since_depth covers it)
        let scope_returned = if min_depth < depth_before {
            dead_since_depth.is_some_and(|d| d >= min_depth + 1)
        } else {
            false
        };

        // If at any point on this line the depth dropped below the dead level,
        // we've left that scope and are no longer in dead code
        if let Some(dead_depth) = dead_since_depth
            && min_depth < dead_depth
        {
            dead_since_depth = None;
        }

        // If we were awaiting else at the effective depth, check if this line continues
        // the chain or finalizes it
        let effective_depth = min_depth as usize;
        ensure_chain_depth(&mut chains, effective_depth);
        if chains[effective_depth].awaiting_else {
            let else_part = extract_else_keyword(trimmed);
            if else_part.is_some() {
                // `else if` continues the chain; bare `else` also covers the remaining path
                if let Some(after_else) = else_part
                    && !trimmed_starts_with_keyword(after_else, "if")
                {
                    chains[effective_depth].has_else = true;
                }
                chains[effective_depth].awaiting_else = false;
            } else if !trimmed.is_empty() && trimmed != "}" {
                // Chain ended without else — finalize
                if chains[effective_depth].all_return && chains[effective_depth].has_else {
                    dead_since_depth = Some(effective_depth as i32);
                }
                chains[effective_depth] = ChainInfo::default();
            }
        }

        // Skip dead code (but always keep lines that close a scope)
        let is_dead = dead_since_depth.is_some() && trimmed != "}";
        if is_dead {
            continue;
        }

        // Update chain state when a braced scope closes
        if min_depth < depth_before {
            ensure_chain_depth(&mut chains, effective_depth);
            if chains[effective_depth].active {
                if !scope_returned {
                    chains[effective_depth].all_return = false;
                }
                // Check if the line continues with `else` after `}`
                let else_after_brace = if trimmed.starts_with('}') {
                    extract_else_keyword(trimmed[1..].trim_start())
                } else {
                    None
                };
                if let Some(after_else) = else_after_brace {
                    // `} else` or `} else if` — chain continues
                    // Only bare `else` (not `else if`) covers the remaining path
                    if !trimmed_starts_with_keyword(after_else, "if") {
                        chains[effective_depth].has_else = true;
                    }
                } else {
                    chains[effective_depth].awaiting_else = true;
                }
            }
        }

        // Start a new if/else chain on standalone `if`
        // (`else if` starts with `else` or `}`, not `if`, so this only matches standalone `if`)
        if trimmed_starts_with_keyword(trimmed, "if") {
            ensure_chain_depth(&mut chains, effective_depth);
            chains[effective_depth] = ChainInfo {
                active: true,
                all_return: true,
                has_else: false,
                awaiting_else: false,
            };
        }

        // Check if this line contains a return/discard
        let has_terminator = trimmed.ends_with(';');
        if has_terminator {
            let is_return = trimmed_starts_with_keyword(trimmed, "return");
            let is_discard = trimmed == "discard;";

            if is_return || is_discard {
                // A return/discard is unconditional only if it's not inside a
                // braceless control-flow body (same line or continuation from previous line)
                let is_conditional =
                    next_line_is_conditional_body || line_starts_with_control_flow(trimmed);
                if !is_conditional {
                    dead_since_depth = Some(depth_before);
                } else if chains.get(depth_before as usize).is_some_and(|c| c.active) {
                    // Conditional return in a braceless body — track that this branch returned
                    chains[depth_before as usize].awaiting_else = true;
                }
            }
        }

        // Handle braceless bodies that are NOT returns — the branch didn't return
        if next_line_is_conditional_body
            && !trimmed.is_empty()
            && chains.get(depth_before as usize).is_some_and(|c| c.active)
        {
            let is_return = trimmed_starts_with_keyword(trimmed, "return");
            let is_discard = trimmed == "discard;";
            if !(is_return || is_discard) {
                chains[depth_before as usize].all_return = false;
                chains[depth_before as usize].awaiting_else = true;
            }
        }

        // Handle same-line control-flow bodies (e.g., `if (x) return 1.0;`, `else x = 5;`,
        // or `} else if (x) return 3.0;`). These are bodies on the SAME line as the
        // control-flow keyword, not braceless bodies on the NEXT line (handled above).
        if has_terminator {
            let control_part = if trimmed.starts_with('}') {
                trimmed[1..].trim_start()
            } else {
                trimmed
            };
            if trimmed_starts_with_keyword(control_part, "if")
                || trimmed_starts_with_keyword(control_part, "else")
            {
                ensure_chain_depth(&mut chains, effective_depth);
                if chains[effective_depth].active {
                    let has_return =
                        contains_keyword(trimmed, "return") || trimmed.ends_with("discard;");
                    if !has_return {
                        chains[effective_depth].all_return = false;
                    }
                    chains[effective_depth].awaiting_else = true;
                }
            }
        }

        // Detect braceless control-flow headers: `if (...)`, `else if (...)`, `else`,
        // `for (...)`, `while (...)` — lines that end without `{` or `;`, meaning the
        // next line is the body
        next_line_is_conditional_body = is_braceless_control_flow_header(trimmed);

        result.push_str(line);
        result.push('\n');
    }

    result
}

/// If the line starts with `else` (possibly after `}`), returns the text after `else` (trimmed).
/// Returns `None` if the line doesn't contain an `else` continuation.
fn extract_else_keyword(trimmed: &str) -> Option<&str> {
    let s = if trimmed.starts_with('}') {
        trimmed[1..].trim_start()
    } else {
        trimmed
    };
    if trimmed_starts_with_keyword(s, "else") {
        Some(s["else".len()..].trim_start())
    } else {
        None
    }
}

fn ensure_chain_depth(chains: &mut Vec<ChainInfo>, depth: usize) {
    if chains.len() <= depth {
        chains.resize(depth + 1, ChainInfo::default());
    }
}

/// Returns true if `trimmed` starts with `keyword` as a whole word.
fn trimmed_starts_with_keyword(trimmed: &str, keyword: &str) -> bool {
    trimmed.starts_with(keyword)
        && trimmed
            .as_bytes()
            .get(keyword.len())
            .is_none_or(|&b| !is_word_char(b))
}

/// Returns true if the line starts with a control-flow keyword (`if`, `else`, `for`, `while`).
/// This means any return/discard on this same line is conditional.
fn line_starts_with_control_flow(trimmed: &str) -> bool {
    trimmed_starts_with_keyword(trimmed, "if")
        || trimmed_starts_with_keyword(trimmed, "else")
        || trimmed_starts_with_keyword(trimmed, "for")
        || trimmed_starts_with_keyword(trimmed, "while")
}

/// Returns true if the line is a control-flow header without braces, meaning the
/// next line is a braceless body. E.g. `if (x > 0)` or `else`.
fn is_braceless_control_flow_header(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.ends_with('{') || trimmed.ends_with(';') {
        return false;
    }
    line_starts_with_control_flow(trimmed)
}

// =====================================================================
// Default return insertion
// naga rejects non-void functions that don't return on all code paths
// See `Default Returns for naga.md`
// =====================================================================

/// Returns the GLSL zero-value literal for common types, or `None` for unknown types.
fn glsl_zero_value(type_name: &str) -> Option<&'static str> {
    match type_name {
        "float" => Some("0.0"),
        "int" => Some("0"),
        "uint" => Some("0u"),
        "bool" => Some("false"),
        "vec2" => Some("vec2(0.0)"),
        "vec3" => Some("vec3(0.0)"),
        "vec4" => Some("vec4(0.0)"),
        "ivec2" => Some("ivec2(0)"),
        "ivec3" => Some("ivec3(0)"),
        "ivec4" => Some("ivec4(0)"),
        "uvec2" => Some("uvec2(0u)"),
        "uvec3" => Some("uvec3(0u)"),
        "uvec4" => Some("uvec4(0u)"),
        "bvec2" => Some("bvec2(false)"),
        "bvec3" => Some("bvec3(false)"),
        "bvec4" => Some("bvec4(false)"),
        "mat2" => Some("mat2(0.0)"),
        "mat3" => Some("mat3(0.0)"),
        "mat4" => Some("mat4(0.0)"),
        _ => None,
    }
}

/// Extract the function name and return type from a function signature,
/// given the position of the opening `(` of the parameter list.
/// Returns `(return_type, function_name)` or `None` if the pattern doesn't match.
fn extract_function_return_type(bytes: &[u8], open_paren: usize) -> Option<(&str, &str)> {
    // Skip whitespace before `(`
    if open_paren == 0 {
        return None;
    }
    let mut i = open_paren - 1;
    while i > 0 && bytes[i].is_ascii_whitespace() {
        i -= 1;
    }

    // Read the function name (identifier going backwards)
    if !is_word_char(bytes[i]) {
        return None;
    }
    let name_end = i + 1;
    while i > 0 && is_word_char(bytes[i - 1]) {
        i -= 1;
    }
    let name_start = i;
    let name = std::str::from_utf8(&bytes[name_start..name_end]).ok()?;

    // Reject GLSL keywords that precede parens in non-function contexts
    if matches!(
        name,
        "if" | "for" | "while" | "switch" | "return" | "layout"
    ) {
        return None;
    }

    // Read the return type token (going backwards past whitespace)
    if i == 0 {
        return None;
    }
    i -= 1;
    while i > 0 && bytes[i].is_ascii_whitespace() {
        i -= 1;
    }
    if !is_word_char(bytes[i]) {
        return None;
    }
    let type_end = i + 1;
    while i > 0 && is_word_char(bytes[i - 1]) {
        i -= 1;
    }
    let return_type = std::str::from_utf8(&bytes[i..type_end]).ok()?;

    Some((return_type, name))
}

/// Adds a default `return <zero_value>;` before the closing `}` of every non-void function
/// whose return type has a known zero value. Dead returns (where all code paths already return)
/// are cleaned up by running `strip_dead_code_after_return` afterwards.
fn add_default_returns(code: &str) -> String {
    let bytes = code.as_bytes();
    // Collect (byte_position_of_closing_brace, zero_value) pairs
    let mut insertions: Vec<(usize, &str)> = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        // Skip preprocessor lines
        if bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                if bytes[i] == b'\\' {
                    i += 1; // skip escaped newlines
                }
                i += 1;
            }
            continue;
        }

        // Look for `(` at global scope (brace depth 0)
        if bytes[i] == b'(' {
            if let Some(close_paren) = find_matching_paren(bytes, i) {
                let after = skip_whitespace(bytes, close_paren + 1);
                if after < bytes.len() && bytes[after] == b'{' {
                    // Looks like a function definition — extract return type
                    if let Some((return_type, _name)) = extract_function_return_type(bytes, i) {
                        if return_type != "void" {
                            if let Some(zero) = glsl_zero_value(return_type) {
                                // Find the matching closing `}`
                                let close_brace = find_matching_brace_position(bytes, after);
                                if let Some(close_pos) = close_brace {
                                    insertions.push((close_pos, zero));
                                }
                                i = close_brace.unwrap_or(after + 1);
                                continue;
                            }
                        }
                        // Void function or unknown type — skip past the body
                        if let Some(close_pos) = find_matching_brace_position(bytes, after) {
                            i = close_pos + 1;
                            continue;
                        }
                    }
                }
                i = close_paren + 1;
                continue;
            }
        }

        i += 1;
    }

    if insertions.is_empty() {
        return code.to_owned();
    }

    // Build output, splicing in default returns before each closing `}`
    let mut result = String::with_capacity(code.len() + insertions.len() * 20);
    let mut last = 0;
    for (close_pos, zero) in &insertions {
        result.push_str(&code[last..*close_pos]);
        result.push_str("return ");
        result.push_str(zero);
        result.push_str(";\n");
        last = *close_pos;
    }
    result.push_str(&code[last..]);
    result
}

/// Find the position of the closing `}` that matches the opening `{` at `open_brace`.
fn find_matching_brace_position(bytes: &[u8], open_brace: usize) -> Option<usize> {
    debug_assert_eq!(bytes[open_brace], b'{');
    let mut depth = 1;
    let mut i = open_brace + 1;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

// =====================================================================
// Global initializer splitting
// See `Unnamed UBO for ISF Inputs.md`
// =====================================================================

/// naga doesn't correctly translate non-const GLSL global variable initializers
/// that reference uniforms: it reads the values but drops the assignments.
/// Work around this by splitting `type name = expr;` at global scope into
/// a bare declaration (`type name;`) and an initialization (`name = expr;`)
/// that gets injected into the main() wrapper where naga handles it correctly.
struct SplitGlobalInitializers {
    code: String,
    initializations: String,
}

/// Splits a string by commas that are not inside parentheses, square brackets, or curly braces.
fn split_by_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;

    for (i, ch) in s.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Extracts the GLSL type from the first declarator.
/// E.g. `"float T = TIME * rate"` -> `"float"`, `"vec3 lgt"` -> `"vec3"`.
fn extract_glsl_type_from_first_declarator(first_declarator: &str) -> &str {
    // Take the part before any '=' to ignore the initializer
    let before_eq = match first_declarator.find('=') {
        Some(pos) => first_declarator[..pos].trim(),
        None => first_declarator.trim(),
    };
    // The type is everything except the last word (variable name)
    match before_eq.rfind(char::is_whitespace) {
        Some(pos) => before_eq[..pos].trim(),
        None => before_eq, // Shouldn't happen for valid declarations, but don't panic
    }
}

// See `Unnamed UBO for ISF Inputs.md`
fn split_global_initializers(code: &str) -> SplitGlobalInitializers {
    let skip_keywords: &[&str] = &[
        "const",
        "layout",
        "uniform",
        "in ",
        "out ",
        "varying",
        "struct",
        "precision",
        "void",
        "#",
        "//",
        "/*",
    ];

    let mut result = String::new();
    let mut initializations = String::new();
    let mut brace_depth: i32 = 0;

    for line in code.lines() {
        let trimmed = line.trim();

        // At global scope (before any braces on this line), check for variable initializers
        if brace_depth == 0
            && trimmed.ends_with(';')
            && !skip_keywords.iter().any(|kw| trimmed.starts_with(kw))
        {
            let inner = &trimmed[..trimmed.len() - 1]; // strip trailing ;
            let declarators = split_by_top_level_commas(inner);
            let has_initializer = declarators.iter().any(|d| d.contains('='));

            if has_initializer {
                let type_name = extract_glsl_type_from_first_declarator(declarators[0].trim());

                for (i, declarator) in declarators.iter().enumerate() {
                    let declarator = declarator.trim();
                    // First declarator already contains the type, subsequent ones don't
                    let full_declarator = if i == 0 {
                        declarator.to_string()
                    } else {
                        format!("{type_name} {declarator}")
                    };

                    if let Some(eq_pos) = full_declarator.find('=') {
                        let before_eq = full_declarator[..eq_pos].trim();
                        let after_eq = full_declarator[eq_pos + 1..].trim();
                        if let Some(name) = before_eq.split_whitespace().last() {
                            result += &format!("{before_eq};\n");
                            initializations += &format!("{name} = {after_eq};\n");
                        }
                    } else {
                        result += &format!("{full_declarator};\n");
                    }
                }
                continue;
            }
        }

        // Track brace depth
        for ch in trimmed.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => brace_depth = (brace_depth - 1).max(0),
                _ => {}
            }
        }

        result += line;
        result += "\n";
    }

    SplitGlobalInitializers {
        code: result,
        initializations,
    }
}

// =====================================================================
// UBO layout extraction
// =====================================================================

#[derive(Debug)]
struct UboLayout {
    pub size: u32,
    pub offsets: Vec<u32>,
}

fn ubo_layout(module: &naga::Module, ubo_name: &str) -> UboLayout {
    let mut offsets = vec![];
    let mut size: u32 = 0;

    for ty in module.types.iter() {
        if ty.1.name.as_deref() == Some(ubo_name)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.1.inner
        {
            size = *span;
            for member in members {
                offsets.push(member.offset);
            }
        }
    }

    UboLayout { size, offsets }
}

// =====================================================================
// ISF metadata -> Variable conversion
// =====================================================================

// TODO better name for that function
fn conv(meta: &isf::Metadata) -> Box<dyn VariableContent> {
    match meta {
        isf::Metadata::Float {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => {
            let metadata = FloatMetadata {
                default: DEFAULT.unwrap_or(FloatMetadata::default().default),
                identity: *IDENTITY,
                min: *MIN,
                max: *MAX,
                ..Default::default()
            };
            Box::new(Float {
                data: FloatData(metadata.default),
                metadata,
            })
        }
        isf::Metadata::Bool { DEFAULT, IDENTITY } => {
            let metadata = BoolMetadata {
                default: DEFAULT.unwrap_or(BoolMetadata::default().default),
                identity: *IDENTITY,
            };
            Box::new(Bool {
                data: BoolData(if metadata.default { 1 } else { 0 }),
                metadata,
            })
        }
        isf::Metadata::Event {} => {
            // TODO maybe we want a separate Event variable, with a button as UI. But for now we just interpret it as a bool
            let metadata = BoolMetadata {
                default: false,
                identity: None,
            };
            Box::new(Bool {
                data: BoolData(if metadata.default { 1 } else { 0 }),
                metadata,
            })
        }
        isf::Metadata::Long {
            DEFAULT,
            IDENTITY,
            VALUES,
            LABELS,
        } => {
            // TODO error if LABELS and VALUES don't have the same size
            let metadata = EnumMetadata {
                default: DEFAULT.unwrap_or(EnumMetadata::default().default),
                identity: *IDENTITY,
                possible_values: VALUES
                    .iter()
                    .zip(LABELS.iter())
                    .map(|(value, label)| EnumPossibleValue {
                        as_int: *value,
                        as_string: label.clone(),
                    })
                    .collect(),
            };
            Box::new(Enum {
                data: EnumData(metadata.default),
                metadata,
            })
        }
        isf::Metadata::Color { DEFAULT, IDENTITY } => {
            let metadata = ColorMetadata {
                default: DEFAULT
                    .map(|arr| ColorData {
                        r: arr[0],
                        g: arr[1],
                        b: arr[2],
                        a: arr[3],
                    })
                    .unwrap_or(ColorMetadata::default().default),
                identity: IDENTITY.map(|arr| ColorData {
                    r: arr[0],
                    g: arr[1],
                    b: arr[2],
                    a: arr[3],
                }),
            };
            Box::new(Color {
                data: metadata.default,
                metadata,
            })
        }
        isf::Metadata::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => {
            let metadata = Vec2Metadata {
                default: DEFAULT
                    .map(|arr| glam::Vec2::new(arr[0], arr[1]))
                    .unwrap_or(Vec2Metadata::default().default),
                identity: IDENTITY.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                min: MIN.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                max: MAX.map(|arr| glam::Vec2::new(arr[0], arr[1])),
            };
            Box::new(Vec2 {
                data: Vec2Data(metadata.default),
                metadata,
            })
        }
        isf::Metadata::Image {} => {
            // TODO error, this function should not handle Image, they should be handled beforehand
            unimplemented!()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_glsl_comments_removes_line_comments() {
        assert_eq!(
            strip_glsl_comments("float x = 1.0; // this is TIME\nfloat y = 2.0;"),
            "float x = 1.0; \nfloat y = 2.0;"
        );
    }

    #[test]
    fn strip_glsl_comments_removes_block_comments() {
        assert_eq!(
            strip_glsl_comments("float x = /* TIME */ 1.0;"),
            "float x =  1.0;"
        );
    }

    #[test]
    fn strip_glsl_comments_removes_multiline_block_comments() {
        assert_eq!(
            strip_glsl_comments("a\n/* block\ncomment\nwith TIME */\nb"),
            "a\n\nb"
        );
    }

    #[test]
    fn strip_glsl_comments_ignores_slash_inside_block_comment() {
        assert_eq!(
            strip_glsl_comments("/* // not a line comment */ real_code"),
            " real_code"
        );
    }

    #[test]
    fn strip_glsl_comments_ignores_block_start_inside_line_comment() {
        assert_eq!(
            strip_glsl_comments("code // /* not a block\nmore_code"),
            "code \nmore_code"
        );
    }

    #[test]
    fn strip_glsl_comments_no_comments() {
        assert_eq!(
            strip_glsl_comments("float x = TIME + 1.0;"),
            "float x = TIME + 1.0;"
        );
    }

    // strip_bare_uniforms tests

    #[test]
    fn strip_bare_uniforms_basic() {
        assert_eq!(strip_bare_uniforms("uniform vec4 MOUSE;"), "vec4 MOUSE;");
    }

    #[test]
    fn strip_bare_uniforms_with_precision() {
        assert_eq!(
            strip_bare_uniforms("uniform highp float x;"),
            "highp float x;"
        );
    }

    #[test]
    fn strip_bare_uniforms_ignores_blocks() {
        let code = "uniform MyBlock { vec4 x; };";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn strip_bare_uniforms_preserves_non_uniform_lines() {
        let code = "vec4 col = vec4(1.0);";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn strip_bare_uniforms_preserves_indentation() {
        assert_eq!(
            strip_bare_uniforms("    uniform int count;"),
            "    int count;"
        );
    }

    #[test]
    fn strip_bare_uniforms_mixed_code() {
        let code = "float x = 1.0;\nuniform vec4 MOUSE;\nvoid main() {}";
        let expected = "float x = 1.0;\nvec4 MOUSE;\nvoid main() {}";
        assert_eq!(strip_bare_uniforms(code), expected);
    }

    #[test]
    fn strip_bare_uniforms_multiline() {
        let code = "uniform vec4\n    MOUSE;";
        let expected = "vec4 MOUSE;";
        assert_eq!(strip_bare_uniforms(code), expected);
    }

    #[test]
    fn strip_bare_uniforms_multiline_block_unchanged() {
        let code = "uniform MyBlock\n{ vec4 x; };";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn contains_keyword_does_not_confuse_time_and_timedelta() {
        assert!(!contains_keyword("TIMEDELTA", "TIME"));
        assert!(contains_keyword("TIMEDELTA", "TIMEDELTA"));
        assert!(contains_keyword("x + TIME * 2.0", "TIME"));
        assert!(!contains_keyword("x + TIME * 2.0", "TIMEDELTA"));
    }

    #[test]
    fn contains_keyword_respects_word_boundaries() {
        assert!(!contains_keyword("MY_FRAMEINDEX", "FRAMEINDEX"));
        assert!(!contains_keyword("FRAMEINDEX_2", "FRAMEINDEX"));
        assert!(contains_keyword("if (FRAMEINDEX == 0)", "FRAMEINDEX"));
        assert!(contains_keyword("FRAMEINDEX", "FRAMEINDEX"));
    }

    #[test]
    fn builtin_detection_ignores_keywords_in_comments() {
        let code = r"
            // Uses TIME to animate
            /* Also uses DATE for something */
            float x = myVariable;
        ";
        let stripped = strip_glsl_comments(code);
        assert!(!contains_keyword(&stripped, "TIME"));
        assert!(!contains_keyword(&stripped, "DATE"));
    }

    #[test]
    fn builtin_detection_finds_keywords_outside_comments() {
        let code = r"
            // This comment mentions TIMEDELTA
            float x = TIME + FRAMEINDEX;
        ";
        let stripped = strip_glsl_comments(code);
        assert!(contains_keyword(&stripped, "TIME"));
        assert!(contains_keyword(&stripped, "FRAMEINDEX"));
        assert!(!contains_keyword(&stripped, "TIMEDELTA"));
        assert!(!contains_keyword(&stripped, "DATE"));
    }

    // =====================================================================
    // expand_isf_image_calls tests
    // =====================================================================

    fn expand_v2(code: &str, image_names: &[&str]) -> String {
        let names: Vec<String> = image_names.iter().map(|s| s.to_string()).collect();
        expand_isf_image_calls(code, &names).unwrap()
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

    fn expand_v2_raw(code: &str, image_names: &[&str]) -> Result<String> {
        let names: Vec<String> = image_names.iter().map(|s| s.to_string()).collect();
        expand_isf_image_calls(code, &names)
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
        // texture2D with a non-image first arg is valid — could be a function parameter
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
        // texture with a non-image first arg is valid — could be a function parameter
        let result = expand_v2_raw("texture(typo, uv)", &["img"]);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "texture(typo, _coollab_flip_y(uv))");
    }

    #[test]
    fn expand_texture2d_with_bias_forwards_bias() {
        // texture2D with a third LOD bias argument — bias is preserved, coord gets Y-flip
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
        // texture(sampler2D(...), uv) is valid — the sampler might come from a function parameter.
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

    // =====================================================
    // User-defined texture function tests
    // =====================================================

    #[test]
    fn expand_user_defined_texture_function_not_flagged() {
        // User defines their own texture() and calls it — should not error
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
        // User defines texture() but also uses IMG_NORM_PIXEL — both should work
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

    // =====================================================
    // split_global_initializers tests
    // =====================================================

    #[test]
    fn split_global_initializers_basic() {
        let result = split_global_initializers("int x = 5;\nvoid main() { x = 3; }");
        assert_eq!(result.code.trim(), "int x;\nvoid main() { x = 3; }");
        assert_eq!(result.initializations.trim(), "x = 5;");
    }

    #[test]
    fn split_global_initializers_uniform_reference() {
        let code = "vec3 iResolution = vec3(RENDERSIZE, 1.0);\nint CELL_SIZE = int(CELLSIZE);\nfloat CELL_SIZE_FLOAT = float(CELL_SIZE);";
        let result = split_global_initializers(code);
        assert_eq!(
            result.code.trim(),
            "vec3 iResolution;\nint CELL_SIZE;\nfloat CELL_SIZE_FLOAT;"
        );
        assert!(
            result
                .initializations
                .contains("iResolution = vec3(RENDERSIZE, 1.0);")
        );
        assert!(
            result
                .initializations
                .contains("CELL_SIZE = int(CELLSIZE);")
        );
        assert!(
            result
                .initializations
                .contains("CELL_SIZE_FLOAT = float(CELL_SIZE);")
        );
    }

    #[test]
    fn split_global_initializers_skips_const() {
        let result = split_global_initializers("const float PI = 3.14159;");
        assert_eq!(result.code.trim(), "const float PI = 3.14159;");
        assert!(result.initializations.is_empty());
    }

    #[test]
    fn split_global_initializers_skips_inside_functions() {
        let code = "void foo() {\n    int x = 5;\n}";
        let result = split_global_initializers(code);
        assert_eq!(result.code.trim(), code);
        assert!(result.initializations.is_empty());
    }

    #[test]
    fn split_global_initializers_skips_layout_declarations() {
        let result = split_global_initializers("layout(location = 0) in vec2 uv;");
        assert!(result.initializations.is_empty());
    }

    #[test]
    fn split_global_initializers_comma_separated() {
        let result = split_global_initializers("float T = TIME * rate, moy = 0.0;");
        assert_eq!(result.code.trim(), "float T;\nfloat moy;");
        assert!(result.initializations.contains("T = TIME * rate;"));
        assert!(result.initializations.contains("moy = 0.0;"));
    }

    #[test]
    fn split_global_initializers_comma_separated_mixed() {
        let result = split_global_initializers("float a = 1.0, b, c = 3.0;");
        assert_eq!(result.code.trim(), "float a;\nfloat b;\nfloat c;");
        assert!(result.initializations.contains("a = 1.0;"));
        assert!(!result.initializations.contains("b ="));
        assert!(result.initializations.contains("c = 3.0;"));
    }

    #[test]
    fn split_global_initializers_comma_inside_parens() {
        let result = split_global_initializers("vec3 v = vec3(1.0, 2.0, 3.0);");
        assert_eq!(result.code.trim(), "vec3 v;");
        assert!(result.initializations.contains("v = vec3(1.0, 2.0, 3.0);"));
    }

    // =====================================================
    // strip_dead_code_after_return tests
    // =====================================================

    #[test]
    fn strip_dead_code_basic() {
        let code = "void foo() {\n    return;\n    int x = 5;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return;"));
        assert!(!result.contains("int x = 5;"));
    }

    #[test]
    fn strip_dead_code_return_with_value() {
        let code = "float foo() {\n    return 1.0;\n    return 2.0;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 1.0;"));
        assert!(!result.contains("return 2.0;"));
    }

    #[test]
    fn strip_dead_code_nested_scope() {
        let code = "void foo() {\n    if (true) {\n        return;\n    }\n    int x = 5;\n}";
        let result = strip_dead_code_after_return(code);
        // Code after the if block should be preserved — the return is in an inner scope
        assert!(result.contains("int x = 5;"));
    }

    #[test]
    fn strip_dead_code_multiple_functions() {
        let code =
            "void foo() {\n    return;\n    int dead = 1;\n}\nvoid bar() {\n    int alive = 2;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(!result.contains("int dead = 1;"));
        assert!(result.contains("int alive = 2;"));
    }

    #[test]
    fn strip_dead_code_discard() {
        let code = "void foo() {\n    discard;\n    int x = 5;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("discard;"));
        assert!(!result.contains("int x = 5;"));
    }

    #[test]
    fn strip_dead_code_preserves_closing_brace() {
        let code = "void foo() {\n    return;\n    int x = 5;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("}"));
    }

    #[test]
    fn strip_dead_code_single_line_if_return() {
        // `if (...) return ...;` on one line — the return is conditional
        let code = "float foo(float i) {\n    if (i < 0.5) return 1.0;\n    if (i < 1.5) return 2.0;\n    return 3.0;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
        assert!(result.contains("return 3.0;"));
    }

    #[test]
    fn strip_dead_code_multiline_braceless_if_return() {
        // `if (...)\n  return ...;` — return on next line is still conditional
        let code =
            "float foo(float i) {\n    if (i < 0.5)\n        return 1.0;\n    return 2.0;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
    }

    #[test]
    fn strip_dead_code_else_return() {
        // `if (...) return; else return;` — both branches return, code after is dead
        let code = "float foo(int x) {\n    if (x == 0) return 1.0;\n    else return 2.0;\n    int dead = 3;\n}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
        assert!(!result.contains("int dead = 3;"));
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn test_has_custom_size() {
        let mut pass = isf::Pass::default();
        pass.WIDTH = None;
        pass.HEIGHT = None;
        assert!(!has_custom_size(&pass));
        pass.WIDTH = Some("$WIDTH".into());
        pass.HEIGHT = None;
        assert!(!has_custom_size(&pass));
        pass.WIDTH = Some("$HEIGHT".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&pass));
        pass.WIDTH = Some("$WIDTH*2".into());
        pass.HEIGHT = None;
        assert!(has_custom_size(&pass));
    }

    // =====================================================
    // strip_dead_code_after_return: if/else chain tests
    // =====================================================

    #[test]
    fn strip_dead_code_braced_if_else_all_return() {
        let code = "\
float foo(int x) {
    if (x == 0) {
        return 1.0;
    } else {
        return 2.0;
    }
    int dead = 3;
}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
        assert!(!result.contains("int dead = 3;"));
    }

    #[test]
    fn strip_dead_code_braceless_if_else_all_return() {
        let code = "\
float foo(int x) {
    if (x == 0)
        return 1.0;
    else
        return 2.0;
    int dead = 3;
}";
        let result = strip_dead_code_after_return(code);
        assert!(!result.contains("int dead = 3;"));
    }

    #[test]
    fn strip_dead_code_if_else_if_else_all_return() {
        let code = "\
float foo(int x) {
    if (x == 0) {
        return 1.0;
    } else if (x == 1) {
        return 2.0;
    } else {
        return 3.0;
    }
    int dead = 4;
}";
        let result = strip_dead_code_after_return(code);
        assert!(!result.contains("int dead = 4;"));
    }

    #[test]
    fn strip_dead_code_if_without_else_preserved() {
        // Without else, the chain doesn't cover all paths — code after is NOT dead
        let code = "\
float foo(int x) {
    if (x == 0)
        return 1.0;
    if (x == 1)
        return 2.0;
    return 3.0;
}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 3.0;"));
    }

    #[test]
    fn strip_dead_code_if_else_not_all_return() {
        // else branch doesn't return — code after is NOT dead
        let code = "\
float foo(int x) {
    if (x == 0) {
        return 1.0;
    } else {
        int y = 2;
    }
    return 3.0;
}";
        let result = strip_dead_code_after_return(code);
        assert!(result.contains("return 3.0;"));
    }

    // =====================================================
    // add_default_returns tests
    // =====================================================

    #[test]
    fn add_default_returns_non_void_function() {
        let code = "\
float foo(float x) {
    if (x < 1.0) return 1.0;
}";
        let result = add_default_returns(code);
        assert!(result.contains("return 0.0;\n}"));
    }

    #[test]
    fn add_default_returns_void_function_unchanged() {
        let code = "\
void foo() {
    if (true) return;
}";
        let result = add_default_returns(code);
        assert!(!result.contains("return 0.0;"));
    }

    #[test]
    fn add_default_returns_vec3() {
        let code = "\
vec3 bar(float x) {
    if (x < 1.0) return vec3(1.0);
}";
        let result = add_default_returns(code);
        assert!(result.contains("return vec3(0.0);\n}"));
    }

    #[test]
    fn add_default_returns_multiple_functions() {
        let code = "\
float foo() {
    return 1.0;
}
vec4 bar(int x) {
    if (x == 0) return vec4(1.0);
}
void baz() {
}";
        let result = add_default_returns(code);
        // foo gets a return (even though it already has one — stripped later)
        assert!(result.contains("return 0.0;\n}"));
        // bar gets a vec4 return
        assert!(result.contains("return vec4(0.0);\n}"));
        // baz is void, no return added
        assert_eq!(
            result.matches("return").count(),
            code.matches("return").count() + 2
        );
    }

    #[test]
    fn add_default_returns_unknown_type_skipped() {
        let code = "\
MyStruct foo() {
    if (true) return x;
}";
        let result = add_default_returns(code);
        // Unknown type — no return added
        assert_eq!(result, code);
    }

    #[test]
    fn add_default_returns_with_parameter_qualifiers() {
        let code = "\
float eval(in float x, in vec3 p) {
    if (x < 1.0) return 1.0;
}";
        let result = add_default_returns(code);
        assert!(result.contains("return 0.0;\n}"));
    }

    // =====================================================
    // Combined: add_default_returns + strip_dead_code
    // =====================================================

    #[test]
    fn add_default_returns_then_strip_dead_if_else_all_return() {
        // Function where all paths return — the added return should be stripped
        let code = "\
float foo(int x) {
    if (x == 0) {
        return 1.0;
    } else {
        return 2.0;
    }
}";
        let result = add_default_returns(code);
        // Default return was added
        assert!(result.contains("return 0.0;"));
        // After stripping dead code, it should be removed
        let result = strip_dead_code_after_return(&result);
        assert!(!result.contains("return 0.0;"));
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
    }

    #[test]
    fn add_default_returns_then_strip_dead_if_chain_no_else() {
        // The flythrough.fs pattern: if-chain without else
        let code = "\
float eval(in float x, in vec3 p) {
    if (x < 1.0)
        return 1.0;
    if (x < 2.0)
        return 2.0;
    if (x < 3.0)
        return 3.0;
}";
        let result = add_default_returns(code);
        let result = strip_dead_code_after_return(&result);
        // The default return should survive (needed because no else)
        assert!(result.contains("return 0.0;"));
        // All original returns preserved
        assert!(result.contains("return 1.0;"));
        assert!(result.contains("return 2.0;"));
        assert!(result.contains("return 3.0;"));
    }
}
