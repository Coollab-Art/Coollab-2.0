//! ISF compilation orchestrator. Walks an ISF shader source + optional vertex
//! shader through the full pipeline: foreign-GLSL fix-ups, ISF v1->v2
//! aliases, input/variable/image/audio discovery, preamble assembly, multi-
//! pass UBO/render-pass node construction, and final wrap-up into a
//! `CompiledModule`.

use super::glsl_transforms::{apply_image_passes, isf_v1_to_v2, rename_vertex_main};
use super::inputs::{
    add_builtin_isf_uniforms, add_imported_images, add_isf_audio_inputs, add_isf_image_inputs,
    add_isf_variable_inputs,
};
use super::parse as isf;
use super::pass_nodes::{
    create_pass_nodes, create_render_size_ubo_nodes, create_ubo_node, UBO_NAME,
};
use crate::compiled_module::{CompiledModule, ModuleSignature};
use crate::error::*;
use crate::glsl::{
    apply_foreign_glsl_fixes, ast, glsl_to_naga_module, has_varying_declarations, ForeignGlslFixes,
    VaryingRewrite,
};
use crate::system_variables::add_system_variables;
use runtime_desc::prelude::*;
use runtime_desc::wgpu;
use std::collections::HashMap;
use std::path::Path;
use tracing::instrument;
use utils::contains_keyword;
use variables::prelude::*;

/// Bind group index for the shared group (main UBO + input images/audio).
pub(super) const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (RENDERSIZE UBO + named buffer textures).
pub(super) const PER_PASS_BIND_GROUP: u32 = 1;

/// Classification of the image-typed ISF inputs encountered during compilation.
/// Used to derive a `ModuleSignature` and the auxiliary-pin index list.
#[derive(Default)]
pub(super) struct ImageInputClassification {
    /// Pin index of the input named `inputImage` (ISF Modifier convention).
    pub input_image_pin: Option<usize>,
    /// Pin index of the input named `startImage` (ISF Transition convention).
    pub start_image_pin: Option<usize>,
    /// Pin index of the input named `endImage` (ISF Transition convention).
    pub end_image_pin: Option<usize>,
    /// Pin indices of all other image inputs (auxiliary, user-configurable).
    pub auxiliary_image_pin_indices: Vec<usize>,
}

/// Compile an ISF shader into a self-contained `CompiledModule`. The module
/// owns its own `RuntimeGraphDesc` (local node and resource indices) and
/// declares its signature plus auxiliary image inputs for the linker.
///
/// Image inputs always become `InputPin` entries on the module's graph;
/// the linker is responsible for wiring them (`crate::link::link_chain`,
/// `wire_input_pin`) or filling them with the magenta debug signal
/// (`crate::link::finalize_for_runtime`).
#[instrument]
pub fn compile(
    path_to_folder_containing_node: &Path,
    node_content: &str,
    isf_name: &str,
) -> Result<CompiledModule> {
    let mut graph_desc = RuntimeGraphDesc::default();
    let isf = isf::parse_isf(node_content)?;
    let base_name = isf_name.strip_suffix(".fs").unwrap_or(isf_name);

    let raw_custom_vertex_code =
        load_custom_vertex_shader(path_to_folder_containing_node, base_name)?;

    // Parse each stage once and apply the foreign-GLSL fixes + ISF v1->v2 aliases. The
    // image-dependent passes (image-call expansion, sampler aliasing) run later in
    // `ShaderCodeBuilder::build`, once the image names are known.
    let fragment_tu = parse_and_adapt_isf_glsl(isf.code, naga::ShaderStage::Fragment)?;
    let custom_vertex_tu = raw_custom_vertex_code
        .as_deref()
        .map(|code| parse_and_adapt_isf_glsl(code, naga::ShaderStage::Vertex))
        .transpose()?;

    // Varyings (both old `varying` and modern `in type name;` declarations) require a vertex shader.
    if custom_vertex_tu.is_none() && has_varying_declarations(&fragment_tu) {
        return Err(format!("This ISF shader uses varying variables but no vertex shader file ('{base_name}.vs') was found alongside it. ISF shaders that use varyings require a corresponding .vs file.").into());
    }

    // Preprocessed, comment-free source used only for keyword detection (TIME,
    // FRAMEINDEX, ...); the actual transforms run on the ASTs above.
    let combined_code = {
        let mut code = ast::emit(&fragment_tu);
        if let Some(vertex_tu) = &custom_vertex_tu {
            code.push('\n');
            code.push_str(&ast::emit(vertex_tu));
        }
        code
    };

    let passes = determine_passes(&isf);
    let named_buffers = collect_named_buffers(isf_name, &passes, &mut graph_desc);

    add_system_variables(&mut graph_desc);

    let ShaderCodeBuildOutput {
        code_builder,
        mut uniforms,
        shared_image_entries,
        has_ubo,
        var_name_in_code_to_var_id,
        image_classification,
    } = build_shader_code(
        &isf,
        &combined_code,
        path_to_folder_containing_node,
        &named_buffers,
        &mut graph_desc,
        isf_name,
    )?;

    let shader_code = code_builder.build(fragment_tu, custom_vertex_tu)?;
    // TODO(ISF) print shader code only when there is a compilation error of the shader
    // println!("{}", shader_code.fragment);

    let compiled_passes = compile_passes(&shader_code, passes.len())?;
    let ubo_node_idx = has_ubo.then(|| {
        create_ubo_node(
            isf_name,
            &compiled_passes.fragment_modules[0],
            &mut uniforms,
            &mut graph_desc,
        )
    });
    let render_size_ubo_nodes = create_render_size_ubo_nodes(
        isf_name,
        &passes,
        &var_name_in_code_to_var_id,
        &mut graph_desc,
    );

    let bind_group_layouts =
        build_bind_group_layouts(has_ubo, shared_image_entries.len(), named_buffers.len());

    let output_node_index = create_pass_nodes(
        isf_name,
        &passes,
        compiled_passes,
        shader_code.vertex_count,
        &named_buffers,
        &shared_image_entries,
        &bind_group_layouts,
        ubo_node_idx.as_ref(),
        &render_size_ubo_nodes,
        &var_name_in_code_to_var_id,
        &mut graph_desc,
    )?;

    graph_desc.set_output_node_index(output_node_index);

    // TODO(ISF) debug option to call print_runtime_graph_desc(&graph_desc) and surface the output

    let (signature, auxiliary_image_pin_indices) =
        derive_module_signature(image_classification, isf_name)?;

    Ok(CompiledModule {
        graph: graph_desc,
        signature,
        auxiliary_image_pin_indices,
        label: base_name.to_owned(),
    })
}

/// Map an `ImageInputClassification` to a `ModuleSignature`, recognizing
/// ISF naming conventions. Returns a user-facing `Err` for malformed
/// inputs -- ISFs come from arbitrary sources (built-in, user-imported,
/// third-party), so the editor surfaces these errors in the UI.
fn derive_module_signature(
    classification: ImageInputClassification,
    isf_name: &str,
) -> Result<(ModuleSignature, Vec<usize>)> {
    let ImageInputClassification {
        input_image_pin,
        start_image_pin,
        end_image_pin,
        auxiliary_image_pin_indices,
    } = classification;

    if let Some(signature) =
        ModuleSignature::from_pins(input_image_pin, start_image_pin, end_image_pin)
    {
        return Ok((signature, auxiliary_image_pin_indices));
    }

    // ModuleSignature::from_pins rejected this combination. Translate the
    // generic "malformed" verdict into an ISF-flavoured error message.
    let message = match (input_image_pin, start_image_pin, end_image_pin) {
        (None, Some(_), None) => format!(
            "ISF '{isf_name}': declares `startImage` without a matching `endImage` (ISF Transition convention requires both)"
        ),
        (None, None, Some(_)) => format!(
            "ISF '{isf_name}': declares `endImage` without a matching `startImage` (ISF Transition convention requires both)"
        ),
        _ => format!(
            "ISF '{isf_name}': declares both `inputImage` and `startImage`/`endImage` inputs; these conventions are mutually exclusive (Modifier vs Transition)"
        ),
    };
    Err(message.into())
}

/// Read the optional `<base_name>.vs` vertex shader sitting next to the ISF file. Missing file is OK.
fn load_custom_vertex_shader(
    path_to_folder_containing_node: &Path,
    base_name: &str,
) -> Result<Option<String>> {
    let vertex_shader_path = path_to_folder_containing_node.join(format!("{base_name}.vs"));
    match std::fs::read_to_string(&vertex_shader_path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!(
            "Failed to read vertex shader '{}': {e}",
            vertex_shader_path.display()
        )
        .into()),
    }
}

/// Parse one ISF shader stage and apply the fixes that don't need the image names. The
/// image-call expansion and sampler aliasing run later, in `ShaderCodeBuilder::build`,
/// once the image names are known.
fn parse_and_adapt_isf_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    // PASSINDEX in a directive can't be resolved (we preprocess with it undefined),
    // so reject it early on the raw source, before parsing strips directives.
    check_no_pass_index_in_directives(raw_code)?;

    let mut translation_unit = ast::parse(raw_code)
        .map_err(|error| -> Error { format!("In the {stage:?} shader: {error}").into() })?;

    apply_foreign_glsl_fixes(
        &mut translation_unit,
        stage,
        ForeignGlslFixes {
            // ISF shaders are OpenGL-style GLSL.
            opengl_to_vulkan: true,
            // location 0 is reserved for the host's isf_FragNormCoord varying.
            rewrite_varyings: VaryingRewrite::FromLocation(1),
            // ISF has a fixed input set, so any bare `uniform` is never fed -> zero it.
            strip_unknown_uniforms: true,
            // ISF shaders use OpenGL's bottom-left Y origin. See `41-Sampler Alias and Inline Y-Flip.md`.
            flip_y: true,
        },
    )?;
    // ISF-specific aliases: `vv_*` from v1 stay valid in v2 shaders that still ship
    // them, but naga doesn't know about that history. See `20-ISF Versions.md`.
    isf_v1_to_v2(&mut translation_unit);
    Ok(translation_unit)
}

/// Reject shaders that branch on `PASSINDEX` inside a preprocessor directive: we
/// preprocess once with `PASSINDEX` undefined, so the directive would silently resolve to
/// the wrong pass. Must run on the raw source, before parsing strips directives. See `79-GLSL AST.md`.
fn check_no_pass_index_in_directives(code: &str) -> Result<()> {
    for line in code.lines() {
        let trimmed = line.trim_start();
        let is_conditional_directive = trimmed.starts_with("#if")
            || trimmed.starts_with("#elif")
            || trimmed.starts_with("#ifdef")
            || trimmed.starts_with("#ifndef");
        if is_conditional_directive && contains_keyword(trimmed, "PASSINDEX") {
            return Err("This ISF shader branches on PASSINDEX inside a preprocessor directive, which we do not support. Use a runtime `if (PASSINDEX == ...)` instead.".into());
        }
    }
    Ok(())
}

/// Build the two bind group layouts an ISF render pipeline needs:
/// - group 0 (shared): main UBO (if any) + imported/input images
/// - group 1 (per-pass): RENDERSIZE UBO + named buffer textures
fn build_bind_group_layouts(
    has_ubo: bool,
    num_shared_images: usize,
    num_named_buffers: usize,
) -> Vec<BindGroupLayoutDesc> {
    let mut shared_layout_entries = Vec::new();
    if has_ubo {
        shared_layout_entries.push(BindGroupLayoutEntryDesc::UniformBuffer);
    }
    for _ in 0..num_shared_images {
        shared_layout_entries.push(BindGroupLayoutEntryDesc::Texture2D);
    }
    let mut per_pass_layout_entries = vec![BindGroupLayoutEntryDesc::UniformBuffer];
    for _ in 0..num_named_buffers {
        per_pass_layout_entries.push(BindGroupLayoutEntryDesc::Texture2D);
    }
    vec![
        BindGroupLayoutDesc {
            entries: shared_layout_entries,
        },
        BindGroupLayoutDesc {
            entries: per_pass_layout_entries,
        },
    ]
}

fn determine_passes(isf: &isf::Isf) -> Vec<isf::Pass> {
    match &isf.meta.PASSES {
        Some(passes) if !passes.is_empty() => passes.clone(),
        _ => vec![isf::Pass::default()],
    }
}

pub(super) struct NamedBuffer {
    pub name: String,
    pub format: wgpu::TextureFormat,
    pub persistent_resource_idx: Option<ResourceIndex>, // Will be None for transient buffers
    pub has_custom_size: bool,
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

pub(super) fn pass_output_format(pass: &isf::Pass) -> wgpu::TextureFormat {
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
    graph_desc: &mut RuntimeGraphDesc,
) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            let format = pass_output_format(pass);
            let persistent_resource_idx = if pass.PERSISTENT == Some(true) {
                Some(
                    graph_desc.add_resource(ResourceDesc::PingPongTexture(PingPongTextureDesc {
                        label: Some(format!("{target} ({isf_name})")),
                        format,
                    })),
                )
            } else {
                None
            };
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                format,
                persistent_resource_idx,
                has_custom_size: has_custom_size(pass),
            });
        }
    }
    named_buffers
}

struct ShaderCodeBuildOutput {
    code_builder: ShaderCodeBuilder,
    uniforms: Vec<UniformDesc>,
    shared_image_entries: Vec<BindGroupEntryDesc>,
    has_ubo: bool,
    var_name_in_code_to_var_id: HashMap<String, VariableId>,
    image_classification: ImageInputClassification,
}

fn build_shader_code(
    isf: &isf::Isf,
    combined_code: &str,
    path_to_folder_containing_node: &Path,
    named_buffers: &[NamedBuffer],
    graph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> Result<ShaderCodeBuildOutput> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = Vec::<UniformDesc>::new();
    let mut shared_image_entries = Vec::<BindGroupEntryDesc>::new();

    add_builtin_isf_uniforms(
        combined_code,
        isf_name,
        &mut code_builder,
        &mut uniforms,
        graph_desc,
    );

    // Process variable inputs first so we know if the UBO will have fields before we assign image bindings.
    let var_name_in_code_to_var_id =
        add_isf_variable_inputs(isf, &mut code_builder, &mut uniforms, graph_desc, isf_name);

    let has_ubo = !uniforms.is_empty();
    let mut shared_next_binding = if has_ubo { 1u32 } else { 0u32 };

    let image_classification = add_isf_image_inputs(
        isf,
        &mut code_builder,
        &mut shared_image_entries,
        &mut shared_next_binding,
        graph_desc,
    );
    add_isf_audio_inputs(
        isf,
        &mut code_builder,
        &mut shared_image_entries,
        &mut shared_next_binding,
        graph_desc,
    );
    add_imported_images(
        isf,
        path_to_folder_containing_node,
        &mut code_builder,
        &mut shared_image_entries,
        &mut shared_next_binding,
        graph_desc,
    )?;

    // Named buffer textures live in group 1, starting at binding 1 (RENDERSIZE UBO holds binding 0).
    let mut per_pass_next_binding = 1u32;
    for buffer in named_buffers {
        code_builder.add_texture_2d(&buffer.name, PER_PASS_BIND_GROUP, per_pass_next_binding);
        per_pass_next_binding += 3;
    }

    Ok(ShaderCodeBuildOutput {
        code_builder,
        uniforms,
        shared_image_entries,
        has_ubo,
        var_name_in_code_to_var_id,
        image_classification,
    })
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

pub(super) struct BuiltShaderCode {
    pub fragment: String,
    pub vertex: String,
    pub vertex_count: u32,
    pub has_custom_vertex_shader: bool,
}

pub(super) struct CompiledPasses {
    pub fragment_modules: Vec<naga::Module>,
    pub vertex_modules: Vec<naga::Module>,
}

fn compile_passes(shader_code: &BuiltShaderCode, num_passes: usize) -> Result<CompiledPasses> {
    let fragment_modules = (0..num_passes)
        .map(|pass_index| {
            let mut defines = naga::FastHashMap::default();
            defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
            defines.insert(
                "__VERSION__".to_owned(),
                crate::glsl::GLSL_VERSION.to_string(),
            );
            glsl_to_naga_module(&shader_code.fragment, naga::ShaderStage::Fragment, defines)
        })
        .collect::<Result<Vec<_>>>()?;

    let vertex_modules = if shader_code.has_custom_vertex_shader {
        // Custom vertex shader: compile per-pass (may use PASSINDEX)
        (0..num_passes)
            .map(|pass_index| {
                let mut defines = naga::FastHashMap::default();
                defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
                defines.insert(
                    "__VERSION__".to_owned(),
                    crate::glsl::GLSL_VERSION.to_string(),
                );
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

// =====================================================================
// ShaderCodeBuilder
// See `22-Unnamed UBO for ISF Inputs.md`
// =====================================================================

#[derive(Default)]
pub(super) struct ShaderCodeBuilder {
    ubo_fields: String,
    texture_declarations: String,
    image_functions: String,
    image_names: Vec<String>,
    /// Declarations for types whose GLSL type differs from UBO representation
    /// (e.g. bool stored as uint). See `40-Bool Input Global Variable.md`.
    pub(super) ubo_type_conversions: String,
}

impl ShaderCodeBuilder {
    pub(super) fn add_ubo_fields(&mut self, line: &str) {
        self.ubo_fields += line;
    }

    fn add_texture_2d_declarations(&mut self, name: &str, group_index: u32, binding_start: u32) {
        let binding_texture = binding_start;
        let binding_sampler = binding_start + 1;
        let binding_size = binding_start + 2;

        self.texture_declarations += &format!(
            r"
layout(set = {group_index}, binding = {binding_texture}) uniform texture2D {name}CoollabTexture;
layout(set = {group_index}, binding = {binding_sampler}) uniform sampler {name}CoollabSampler;
layout(set = {group_index}, binding = {binding_size}) uniform vec2 {name}CoollabSize;"
        );
        self.image_names.push(name.to_owned());
    }

    /// Sampling functions for PASSES buffers and other textures rendered at a known size.
    /// No letterboxing - UVs map 1:1 to the texture.
    pub(super) fn add_texture_2d(&mut self, name: &str, group_index: u32, binding_start: u32) {
        self.add_texture_2d_declarations(name, group_index, binding_start);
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
    }

    /// Sampling functions for external images that letterbox into RENDERSIZE
    /// (image fits, transparent bars elsewhere), instead of the default 1:1 UV
    /// mapping.
    ///
    /// Currently unused: IMPORTED images use `add_texture_2d` to match VVISFKit's
    /// `IMG_NORM_PIXEL` semantics (direct sample at coord in [0,1]^2), which the
    /// snapshot tests validate against the official ISF preview website. Kept
    /// available for a future opt-in (per-IMPORTED metadata flag, or a dedicated
    /// letterbox node) when a shader author explicitly wants aspect-ratio fit.
    /// See `73-IMPORTED Image Sampling.md`.
    #[allow(dead_code)]
    pub(super) fn add_texture_2d_letterboxed(
        &mut self,
        name: &str,
        group_index: u32,
        binding_start: u32,
    ) {
        self.add_texture_2d_declarations(name, group_index, binding_start);
        self.image_functions += &format!(
            r"
vec2 _coollab_letterbox_uv_{name}(vec2 norm_coord) {{
    float img_aspect = {name}CoollabSize.x / {name}CoollabSize.y;
    float rdr_aspect = RENDERSIZE.x / RENDERSIZE.y;
    vec2 scale;
    vec2 offset;
    if (img_aspect > rdr_aspect) {{
        scale = vec2(1.0, rdr_aspect / img_aspect);
        offset = vec2(0.0, (1.0 - scale.y) * 0.5);
    }} else {{
        scale = vec2(img_aspect / rdr_aspect, 1.0);
        offset = vec2((1.0 - scale.x) * 0.5, 0.0);
    }}
    return (norm_coord - offset) / scale;
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    vec2 uv = _coollab_letterbox_uv_{name}(coord);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) return vec4(0.0);
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(uv.x, 1.0 - uv.y));
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    vec2 uv = _coollab_letterbox_uv_{name}(coord);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) return vec4(0.0);
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(uv.x, 1.0 - uv.y), bias);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return _coollab_img_norm_pixel_{name}(coord / RENDERSIZE);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_norm_pixel_{name}(coord / RENDERSIZE, bias);
}}
"
        );
    }

    /// Audio waveform: reads R channel, centers around 0.5, replicates to RGBA.
    /// See `56-ISF Audio.md`.
    pub(super) fn add_texture_2d_audio_waveform(
        &mut self,
        name: &str,
        group_index: u32,
        binding_start: u32,
    ) {
        self.add_texture_2d_declarations(name, group_index, binding_start);
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y)).r * 0.5 + 0.5;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y), bias).r * 0.5 + 0.5;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize).r * 0.5 + 0.5;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize, bias).r * 0.5 + 0.5;
    return vec4(v, v, v, 1.0);
}}
"
        );
    }

    /// Audio data that is already in 0..1 range (FFT magnitudes, RMS volume):
    /// reads R channel, replicates to RGBA, no centering.
    /// See `56-ISF Audio.md`.
    pub(super) fn add_texture_2d_audio_raw(
        &mut self,
        name: &str,
        group_index: u32,
        binding_start: u32,
    ) {
        self.add_texture_2d_declarations(name, group_index, binding_start);
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y)).r;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, 1.0 - coord.y), bias).r;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize).r;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    float v = texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize, bias).r;
    return vec4(v, v, v, 1.0);
}}
"
        );
    }

    pub(super) fn build(
        self,
        mut fragment_tu: ast::TranslationUnit,
        custom_vertex_tu: Option<ast::TranslationUnit>,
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
layout (set = {SHARED_BIND_GROUP}, binding = 0) uniform {UBO_NAME} {{
    {ubo_fields}
}};"
            )
        };
        let ubo_type_conversions = &self.ubo_type_conversions;
        let shared_preamble = format!(
            r"
{ubo_declaration}
layout (set = {PER_PASS_BIND_GROUP}, binding = 0) uniform _coollab_RenderSizeUBO {{
    vec2 RENDERSIZE;
}};
{texture_declarations}
{image_functions}
{ubo_type_conversions}
"
        );

        // The image-dependent ISF passes (the generic fixes already ran in
        // `parse_and_adapt_isf_glsl`).
        let has_custom_vertex_shader = custom_vertex_tu.is_some();
        apply_image_passes(&mut fragment_tu, &self.image_names)?;
        let fragment_code = ast::emit(&fragment_tu);

        let (vertex_code, vertex_count) = match custom_vertex_tu {
            Some(mut vertex_tu) => {
                apply_image_passes(&mut vertex_tu, &self.image_names)?;
                // gl_Position is write-only in Vulkan/WGSL, but ISF vertex shaders read
                // it back after isf_vertShaderInit() sets it. Redirect to a readable
                // variable, then copy to gl_Position via the wrapper main() below.
                rename_vertex_main(&mut vertex_tu);
                let vertex_code = ast::emit(&vertex_tu);
                (
                    format!(
                        "\
{CUSTOM_VERTEX_HEADER}
{shared_preamble}
{vertex_code}
void main() {{
    _isf_user_main();
    gl_Position = _isf_gl_Position;
}}
"
                    ),
                    6,
                )
            }
            None => (DEFAULT_VERTEX_SHADER.to_owned(), 3),
        };

        // HACK(ISF) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that ISF shaders expect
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
            has_custom_vertex_shader,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passindex_in_directive_is_rejected() {
        // A directive branching on PASSINDEX would bake in the wrong pass - reject it.
        assert!(
            check_no_pass_index_in_directives("#if PASSINDEX == 0\nvoid main() {}\n#endif")
                .is_err()
        );
    }

    #[test]
    fn passindex_in_runtime_if_is_allowed() {
        // The spec-compliant usage: PASSINDEX in a runtime `if`, not a directive.
        assert!(
            check_no_pass_index_in_directives("void main() { if (PASSINDEX == 0) {} }").is_ok()
        );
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
}
