//! ISF compilation orchestrator: `DtnIsf` drives an ISF shader source
//! (+ optional vertex shader) through the stages declared below, expanding into
//! the caller's graph.

use super::glsl_transforms::{apply_image_passes, isf_v1_to_v2, rename_vertex_main};
use super::inputs::{
    add_builtin_isf_uniforms, add_imported_images, add_isf_audio_inputs, add_isf_image_inputs,
    add_isf_variable_inputs, input_pin_of_isf_input,
};
use super::parse as isf;
use super::pass_nodes::{IsfExpansion, SHARED_UBO_NAME, compute_render_size_fields};
use crate::data_graph::*;
use crate::glsl::{
    ForeignGlslFixes, GLSL_VERSION, VaryingRewrite, apply_foreign_glsl_fixes, ast,
    glsl_to_naga_module, has_varying_declarations,
};
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use std::collections::HashMap;
use std::path::Path;
use tracing::instrument;
use utils::{Error, Result, ResultExt, contains_keyword, unsupported_error, user_error};

/// Bind group index for the shared group (the single UBO + input images/audio).
pub(super) const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (named buffer textures only - no UBO).
pub(super) const PER_PASS_BIND_GROUP: u32 = 1;

// The per-image GLSL binding names this codegen authors - the single source of
// the `Coollab*` suffix convention. The resource tables (`pass_nodes`) and the
// macro expansion (`glsl_transforms`) must produce these exact identifiers.
pub(super) fn texture_binding_name(image: &str) -> String {
    format!("{image}CoollabTexture")
}
pub(super) fn sampler_binding_name(image: &str) -> String {
    format!("{image}CoollabSampler")
}
pub(super) fn size_field_name(image: &str) -> String {
    format!("{image}CoollabSize")
}

/// An ISF shader as a composite node. Every ISF input - image or value - is a
/// pin named after the input; value pins carry the metadata (range, default,
/// options) derived from the ISF JSON, and the caller decides what feeds them
/// (an upstream node, a constant, or a user-controlled variable via
/// `plug_unwired_value_inputs_with_variables`). Composition roles (Modifier's
/// `inputImage`, Transition's `startImage`/`endImage`) are a convention the
/// linker derives from the image pin names.
#[derive(Debug, Clone, DataNode)]
pub struct DtnIsf {
    folder: std::path::PathBuf,
    content: String,
    isf_name: String,
    /// The variable-ID scope the pluggers derive from `label()`, so it must be
    /// unique among the nodes of one compilation unit: a caller placing the same
    /// ISF twice sets a distinct label on each, or their variables collide.
    /// Defaults to the ISF's base name. Deliberately a workaround rather than a
    /// fix - see `173-Editor Graph Preview.md` and [[Node Identity]].
    pub label: String,
    inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnIsf {
    /// Parses the ISF JSON header to declare the pins; the shader itself
    /// compiles in `expand_into`. Also what loaded differently from what the
    /// file asked for (`Isf::warnings`), for the app to show.
    pub fn new(
        path_to_folder_containing_node: &Path,
        node_content: &str,
        isf_name: &str,
    ) -> Result<(Self, Vec<Error>)> {
        let isf = isf::parse_isf(node_content)?;
        let base_name = base_name_of(isf_name);
        let inputs = isf
            .meta
            .INPUTS
            .iter()
            .filter_map(|input| input_pin_of_isf_input(input).transpose())
            .collect::<Result<Vec<_>>>()?;
        let node = Self {
            folder: path_to_folder_containing_node.to_owned(),
            content: node_content.to_owned(),
            isf_name: isf_name.to_owned(),
            label: base_name.to_owned(),
            inputs,
        };
        Ok((node, isf.warnings))
    }
}

impl DtnIsf {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

/// The ISF file's name without its `.fs` extension - what its sibling files are
/// named after, and the default `DtnIsf::label`.
fn base_name_of(isf_name: &str) -> &str {
    isf_name.strip_suffix(".fs").unwrap_or(isf_name)
}

/// The vertex shader is the `<base_name>.vs` file sitting next to the ISF file. `Ok(None)` if absent.
fn load_custom_vertex_shader(
    path_to_folder_containing_node: &Path,
    base_name: &str,
) -> Result<Option<String>> {
    let vertex_shader_path = path_to_folder_containing_node.join(format!("{base_name}.vs"));
    // TODO(Web) see the same TODO in `inputs.rs`.
    #[allow(clippy::disallowed_methods)]
    match std::fs::read_to_string(&vertex_shader_path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::from(error).context(format!(
            "could not read the vertex shader '{}'",
            vertex_shader_path.display()
        ))),
    }
}

/// Applies only the fixes that don't need the image names. The image-call expansion
/// and sampler aliasing run later, in `ShaderCodeBuilder::build`, once the image names
/// are known.
fn parse_and_adapt_isf_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    // PASSINDEX in a directive can't be resolved (we preprocess with it undefined),
    // so reject it early on the raw source, before parsing strips directives.
    check_no_pass_index_in_directives(raw_code)?;

    let mut translation_unit =
        ast::parse(raw_code).with_context(|| format!("In the {stage:?} shader"))?;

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

/// We preprocess once with `PASSINDEX` undefined, so a directive branching on it would
/// silently resolve to the wrong pass. Must run on the raw source, before parsing strips
/// directives. See `79-GLSL AST.md`.
fn check_no_pass_index_in_directives(code: &str) -> Result<()> {
    for line in code.lines() {
        let trimmed = line.trim_start();
        let is_conditional_directive = trimmed.starts_with("#if")
            || trimmed.starts_with("#elif")
            || trimmed.starts_with("#ifdef")
            || trimmed.starts_with("#ifndef");
        if is_conditional_directive && contains_keyword(trimmed, "PASSINDEX") {
            return Err(unsupported_error!(
                "this ISF shader branches on PASSINDEX inside a preprocessor directive"
            )
            .fix("branch at runtime instead: `if (PASSINDEX == ...)`"));
        }
    }
    Ok(())
}

fn determine_passes(isf: &isf::Isf) -> Vec<isf::Pass> {
    let mut passes = match &isf.meta.PASSES {
        Some(passes) if !passes.is_empty() => passes.clone(),
        _ => vec![isf::Pass::default()],
    };
    // WIDTH/HEIGHT only size named TARGET buffers; a pass without a TARGET
    // renders at the requested render size and its size expressions are ignored.
    // Matches both reference implementations (VVISF-GL and the JS
    // port). Stripping them here lets everything downstream (render-size
    // expressions, RENDERSIZE UBO fields, size-key dedup) treat such passes as
    // plain render-size passes.
    for pass in &mut passes {
        if pass.TARGET.is_none() {
            pass.WIDTH = None;
            pass.HEIGHT = None;
        }
    }
    passes
}

pub(super) struct NamedBuffer {
    pub name: String,
    pub format: wgpu::TextureFormat,
    pub persistent_history_id: Option<FrameHistoryId>, // None for transient buffers
    pub has_custom_size: bool,
}

/// A shared-group texture binding: the name it binds under in the shader and the
/// node producing the image (a `GraphInput` for an ISF INPUT, a `LoadImage` for
/// an IMPORTED image, a `MultiChannelBufferToImage` for audio). `create_pass_nodes`
/// turns each into a render-pass input pin + `Connection`.
pub(super) struct SharedImageEntry {
    pub name: String,
    pub producer: OutputPin<DtyImage>,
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

fn collect_named_buffers(passes: &[isf::Pass], isf_name: &str) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            let format = pass_output_format(pass);
            let persistent_history_id =
                (pass.PERSISTENT == Some(true)).then(|| FrameHistoryId::stable(isf_name, target));
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                format,
                persistent_history_id,
                has_custom_size: has_custom_size(pass),
            });
        }
    }
    named_buffers
}

struct ShaderCodeBuildOutput {
    code_builder: ShaderCodeBuilder,
    uniforms: UniformProducers,
    shared_image_entries: Vec<SharedImageEntry>,
    /// The producer connected to each value input pin, keyed by the name the
    /// shader code (and render-size expressions) use.
    value_input_producers: HashMap<String, OutputPin<TypedAtConstruction>>,
}

fn build_shader_code(
    isf: &isf::Isf,
    combined_code: &str,
    path_to_folder_containing_node: &Path,
    named_buffers: &[NamedBuffer],
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    graph_desc: &mut IrGraph,
    isf_name: &str,
) -> Result<ShaderCodeBuildOutput> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = UniformProducers::new();
    let mut shared_image_entries = Vec::<SharedImageEntry>::new();

    add_builtin_isf_uniforms(
        combined_code,
        isf_name,
        &mut code_builder,
        &mut uniforms,
        graph_desc,
    )?;

    // Process variable inputs first so we know if the UBO will have fields before we assign image bindings.
    let value_input_producers = add_isf_variable_inputs(
        isf,
        input_producers,
        &mut code_builder,
        &mut uniforms,
        graph_desc,
    )?;

    add_isf_image_inputs(
        isf,
        input_producers,
        &mut code_builder,
        &mut shared_image_entries,
    )?;
    add_isf_audio_inputs(
        isf,
        &mut code_builder,
        &mut shared_image_entries,
        graph_desc,
    )?;
    add_imported_images(
        isf,
        path_to_folder_containing_node,
        &mut code_builder,
        &mut shared_image_entries,
        graph_desc,
    )?;

    for buffer in named_buffers {
        code_builder.add_texture_2d(&buffer.name, PER_PASS_BIND_GROUP);
    }

    Ok(ShaderCodeBuildOutput {
        code_builder,
        uniforms,
        shared_image_entries,
        value_input_producers,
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

fn compile_passes(
    shader_code: &BuiltShaderCode,
    num_passes: usize,
    per_pass_render_size_field: &[String],
) -> Result<CompiledPasses> {
    let per_pass_defines = |pass_index: usize| {
        let mut defines = naga::FastHashMap::default();
        defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
        defines.insert("__VERSION__".to_owned(), GLSL_VERSION.to_string());
        defines.insert(
            "RENDERSIZE".to_owned(),
            per_pass_render_size_field[pass_index].clone(),
        );
        defines
    };

    let fragment_modules = (0..num_passes)
        .map(|pass_index| {
            glsl_to_naga_module(
                &shader_code.fragment,
                naga::ShaderStage::Fragment,
                per_pass_defines(pass_index),
            )
        })
        .collect::<Result<Vec<_>>>()?;

    let vertex_modules = if shader_code.has_custom_vertex_shader {
        // Custom vertex shader: compile per-pass (may use PASSINDEX / RENDERSIZE)
        (0..num_passes)
            .map(|pass_index| {
                glsl_to_naga_module(
                    &shader_code.vertex,
                    naga::ShaderStage::Vertex,
                    per_pass_defines(pass_index),
                )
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
    /// Next free binding per bind group. Bindings are allocated in declaration
    /// order; their concrete values only matter to the shader itself - the
    /// pipeline reflects them back. See `110-Bind Groups from Shader Reflection.md`.
    next_binding_per_group: HashMap<u32, u32>,
    /// The shared UBO's binding, allocated by the first `add_ubo_fields` call (or
    /// in `build` if the shader has no variables but has texture-size fields).
    shared_ubo_binding: Option<u32>,
    /// Declarations for types whose GLSL type differs from UBO representation
    /// (e.g. bool stored as uint). See `40-Bool Input Global Variable.md`.
    pub(super) ubo_type_conversions: String,
}

impl ShaderCodeBuilder {
    fn allocate_binding(&mut self, group_index: u32) -> u32 {
        let next = self.next_binding_per_group.entry(group_index).or_default();
        let binding = *next;
        *next += 1;
        binding
    }

    pub(super) fn add_ubo_fields(&mut self, line: &str) {
        if self.shared_ubo_binding.is_none() {
            self.shared_ubo_binding = Some(self.allocate_binding(SHARED_BIND_GROUP));
        }
        self.ubo_fields += line;
    }

    fn add_texture_2d_declarations(&mut self, name: &str, group_index: u32) {
        let binding_texture = self.allocate_binding(group_index);
        let binding_sampler = self.allocate_binding(group_index);
        let texture_name = texture_binding_name(name);
        let sampler_name = sampler_binding_name(name);

        // The texture's pixel size (`{name}CoollabSize`) is not declared here: it
        // is a field of the shared UBO emitted in `build`.
        self.texture_declarations += &format!(
            r"
layout(set = {group_index}, binding = {binding_texture}) uniform texture2D {texture_name};
layout(set = {group_index}, binding = {binding_sampler}) uniform sampler {sampler_name};"
        );
        self.image_names.push(name.to_owned());

        // The single point where every ISF image sampling goes through, so the
        // filtering strategy is one edit away. Hardware bilinear on mip 0 only
        // (`MipmapMode::Off` clamps the LOD), matching the reference
        // implementation VVISF: GL_LINEAR min/mag, no mipmaps, so a shader's LOD
        // bias is ignored.
        //
        // The hardware sampler quantizes the interpolation fraction with
        // vendor-specific precision, so renders are not bit-identical across
        // platforms; a `texelFetch` + manual `mix` version is deterministic but
        // costs ~1.8x on multi-tap shaders (blurs) so we don't do it.
        // See `132-Texture Sampling and VVISF Parity.md`.
        //
        // `uv` is in wgpu convention (Y=0 at top), i.e. already Y-flipped by the caller.
        self.image_functions += &format!(
            r"
vec4 _coollab_sample_{name}(vec2 uv) {{
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), uv);
}}
"
        );
    }

    /// Sampling functions for PASSES buffers and other textures rendered at a known size.
    /// No letterboxing - UVs map 1:1 to the texture.
    pub(super) fn add_texture_2d(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
        // Per-image functions for sampling with Y-flip. ISF coordinates
        // (isf_FragNormCoord, gl_FragCoord after the Y-flip hack) are in OpenGL
        // convention (Y=0 at bottom), but wgpu texture UV has Y=0 at top.
        // The bias overloads ignore the bias: the reference implementation (VVISF)
        // has no mipmaps, so GL ignores the bias there too.
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    return _coollab_sample_{name}(vec2(coord.x, 1.0 - coord.y));
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_sample_{name}(vec2(coord.x, 1.0 - coord.y));
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return _coollab_sample_{name}(vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_sample_{name}(vec2(coord.x, {name}CoollabSize.y - coord.y) / {name}CoollabSize);
}}
"
        );
    }

    /// Letterboxes the image into RENDERSIZE (image fits, transparent bars elsewhere),
    /// instead of the default 1:1 UV mapping of `add_texture_2d`.
    ///
    /// Currently unused: IMPORTED images use `add_texture_2d` to match VVISFKit's
    /// `IMG_NORM_PIXEL` semantics, kept available for a future aspect-ratio-fit opt-in.
    /// See `73-IMPORTED Image Sampling.md`.
    #[allow(dead_code)]
    pub(super) fn add_texture_2d_letterboxed(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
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
    return _coollab_sample_{name}(vec2(uv.x, 1.0 - uv.y));
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_norm_pixel_{name}(coord);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return _coollab_img_norm_pixel_{name}(coord / RENDERSIZE);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_norm_pixel_{name}(coord / RENDERSIZE);
}}
"
        );
    }

    /// Audio waveform: reads R channel, centers around 0.5, replicates to RGBA.
    /// See `56-ISF Audio.md`.
    pub(super) fn add_texture_2d_audio_waveform(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    float v = _coollab_sample_{name}(vec2(coord.x, 1.0 - coord.y)).r * 0.5 + 0.5;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_norm_pixel_{name}(coord);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return _coollab_img_norm_pixel_{name}(coord / {name}CoollabSize);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_pixel_{name}(coord);
}}
"
        );
    }

    /// Audio data that is already in 0..1 range (FFT magnitudes, RMS volume):
    /// reads R channel, replicates to RGBA, no centering.
    /// See `56-ISF Audio.md`.
    pub(super) fn add_texture_2d_audio_raw(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
        self.image_functions += &format!(
            r"
vec4 _coollab_img_norm_pixel_{name}(vec2 coord) {{
    float v = _coollab_sample_{name}(vec2(coord.x, 1.0 - coord.y)).r;
    return vec4(v, v, v, 1.0);
}}
vec4 _coollab_img_norm_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_norm_pixel_{name}(coord);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord) {{
    return _coollab_img_norm_pixel_{name}(coord / {name}CoollabSize);
}}
vec4 _coollab_img_pixel_{name}(vec2 coord, float bias) {{
    return _coollab_img_pixel_{name}(coord);
}}
"
        );
    }

    pub(super) fn build(
        mut self,
        mut fragment_tu: ast::TranslationUnit,
        custom_vertex_tu: Option<ast::TranslationUnit>,
        output_render_size_fields: &[String],
    ) -> Result<BuiltShaderCode> {
        // Shared preamble: the single UBO, texture bindings, per-image functions.
        // Used by both fragment and custom vertex shaders.
        // Group 0 (shared): the UBO (variables + texture sizes + RENDERSIZE) + imported/input images
        // Group 1 (per-pass): named buffer textures only (no UBO)
        //
        // The UBO holds the INPUT/builtin uniforms, every texture's pixel size,
        // and every distinct output render size in one block (members are
        // global-scope identifiers, so `{name}CoollabSize`, the output-size fields,
        // and variable reads stay unqualified). All of it is frame-constant. Each
        // pass reads its own size via a compile-time `#define RENDERSIZE <field>`.
        let shared_ubo_declaration = {
            let has_size_fields =
                !self.image_names.is_empty() || !output_render_size_fields.is_empty();
            if self.shared_ubo_binding.is_none() && !has_size_fields {
                String::new() // No variables, no textures, no output sizes -> no block.
            } else {
                let binding = match self.shared_ubo_binding {
                    Some(binding) => binding,
                    None => self.allocate_binding(SHARED_BIND_GROUP),
                };
                let variable_fields = &self.ubo_fields;
                let texture_size_fields = self
                    .image_names
                    .iter()
                    .map(|name| format!("    vec2 {};\n", size_field_name(name)))
                    .collect::<String>();
                let output_size_fields = output_render_size_fields
                    .iter()
                    .map(|field| format!("    vec2 {field};\n"))
                    .collect::<String>();
                format!(
                    r"
layout (set = {SHARED_BIND_GROUP}, binding = {binding}) uniform {SHARED_UBO_NAME} {{
    {variable_fields}
{texture_size_fields}{output_size_fields}}};"
                )
            }
        };
        let texture_declarations = &self.texture_declarations;
        let image_functions = &self.image_functions;
        let ubo_type_conversions = &self.ubo_type_conversions;
        let shared_preamble = format!(
            r"
{shared_ubo_declaration}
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

impl TypedDataNode for DtnIsf {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends the whole compiled ISF (UBOs, pipelines, one render pass per
    /// PASS) into `graph`, returning the final pass's image. All pins must be
    /// connected first.
    #[instrument(level = "debug", skip_all)]
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let isf_name = &self.isf_name;
        // Its warnings were handed over by `new`, from the same content.
        let isf = isf::parse_isf(&self.content)?;
        // The file's own name, not `label`: `label` is the caller-chosen
        // instance identity and may differ from the file it came from.
        let base_name = base_name_of(isf_name);

        // The producers the caller connected, keyed by ISF input name.
        let input_producers: HashMap<String, OutputPin<TypedAtConstruction>> = self
            .inputs
            .iter()
            .filter_map(|pin| Some((pin.name.clone(), pin.producer()?)))
            .collect();

        let raw_custom_vertex_code = load_custom_vertex_shader(&self.folder, base_name)?;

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
            return Err(user_error!(
                "this ISF shader uses varying variables, but no vertex shader '{base_name}.vs' is next to it"
            )
            .fix(format!("add the vertex shader '{base_name}.vs' that writes its varyings")));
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
        let named_buffers = collect_named_buffers(&passes, isf_name);
        // Which shared-UBO field each pass's RENDERSIZE reads (a compile-time fact),
        // plus the new output-size fields to add to the shared UBO.
        let render_size_fields = compute_render_size_fields(&passes);
        let output_render_size_field_names: Vec<String> = render_size_fields
            .output_fields
            .iter()
            .map(|(name, _)| name.clone())
            .collect();

        let ShaderCodeBuildOutput {
            code_builder,
            uniforms,
            shared_image_entries,
            value_input_producers,
        } = build_shader_code(
            &isf,
            &combined_code,
            &self.folder,
            &named_buffers,
            &input_producers,
            graph,
            isf_name,
        )?;

        let shader_code = code_builder.build(
            fragment_tu,
            custom_vertex_tu,
            &output_render_size_field_names,
        )?;
        // TODO(ISF) print shader code only when there is a compilation error of the shader
        // println!("{}", shader_code.fragment);

        // All passes compile from the same fragment source (only the PASSINDEX and
        // RENDERSIZE defines vary, and neither can alter declarations), so pass 0's
        // module serves for reflecting the UBO block's layout.
        let compiled_passes = compile_passes(
            &shader_code,
            passes.len(),
            &render_size_fields.per_pass_field,
        )?;
        let mut expansion = IsfExpansion::new(
            isf_name,
            &passes,
            &shared_image_entries,
            &value_input_producers,
            graph,
        )?;

        // Built after the render-size expressions: the shared UBO's size fields reuse them.
        let shared_ubo = expansion.shared_ubo(
            uniforms,
            &render_size_fields.output_fields,
            &compiled_passes.fragment_modules[0],
        )?;

        // TODO(ISF) debug option to print the graph and surface the output

        expansion.pass_nodes(
            compiled_passes,
            shader_code.vertex_count,
            &named_buffers,
            shared_ubo,
        )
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
