//! ISF compilation orchestrator: an ISF's pins read from its header
//! ([`signature_of`]), and its shader source (+ optional vertex shader) driven
//! through the stages declared below into a graph ([`add_isf_nodes`]).

use super::glsl_transforms::{apply_image_passes, isf_v1_to_v2, rename_vertex_main};
use super::inputs::{
    add_builtin_isf_uniforms, add_imported_images, add_isf_audio_inputs, add_isf_image_inputs,
    add_isf_variable_inputs, input_pin_of_isf_input,
};
use super::parse as isf;
use super::pass_nodes::{
    IsfExpansion, RenderSizeFields, SHARED_UBO_NAME, compute_render_size_fields,
};
use compiler::image::flat_color_initial;
use compiler::ir::*;
use compiler::pin::*;
use compiler::{GlslUniformBlock, Signature};
use glsl_utils::{
    ForeignGlslFixes, GLSL_VERSION, VaryingRewrite, apply_foreign_glsl_fixes, ast,
    glsl_to_naga_module, has_varying_declarations,
};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use scene_format::FileOnDisk;
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;
use std::sync::Arc;
use tasks::TaskContext;
use tracing::instrument;
use utils::{Error, Result, ResultExt, contains_keyword, unsupported_error, user_error};
use values::prelude::ColorValue;

/// Bind group index for the shared group (the single UBO + input images/audio).
pub(super) const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (named buffer textures only - no UBO).
pub(super) const PER_PASS_BIND_GROUP: u32 = 1;

// The per-image GLSL names this codegen authors - the single source of the
// convention. The resource tables (`pass_nodes`) and the macro expansion
// (`glsl_transforms`) must produce these exact identifiers.
pub(super) fn texture_binding_name(image: &str) -> String {
    format!("{image}CoollabTexture")
}
pub(super) fn sampler_binding_name(image: &str) -> String {
    format!("{image}CoollabSampler")
}
pub(super) fn size_field_name(image: &str) -> String {
    format!("{image}CoollabSize")
}
pub(super) fn sample_function_name(image: &str) -> String {
    format!("_coollab_sample_{image}")
}
pub(super) fn norm_pixel_function_name(image: &str) -> String {
    format!("_coollab_img_norm_pixel_{image}")
}
pub(super) fn pixel_function_name(image: &str) -> String {
    format!("_coollab_img_pixel_{image}")
}

/// One pin per ISF input, named after it, in INPUTS order.
pub(crate) fn signature_of(isf: &isf::ParsedIsf) -> Result<Signature> {
    let inputs = isf
        .header
        .INPUTS
        .iter()
        .filter_map(|input| input_pin_of_isf_input(input).transpose())
        .collect::<Result<Vec<_>>>()?;
    Ok(Signature {
        inputs,
        output: OutputPinSpec::new("image", DataType::Image),
    })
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
    verify_no_pass_index_in_directives(raw_code)?;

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
fn verify_no_pass_index_in_directives(code: &str) -> Result<()> {
    for line in code.lines() {
        let trimmed = line.trim_start();
        // `#if` also covers `#ifdef` and `#ifndef`.
        let is_conditional_directive = trimmed.starts_with("#if") || trimmed.starts_with("#elif");
        if is_conditional_directive && contains_keyword(trimmed, "PASSINDEX") {
            return Err(unsupported_error!(
                "this ISF shader branches on PASSINDEX inside a preprocessor directive"
            )
            .fix("branch at runtime instead: `if (PASSINDEX == ...)`"));
        }
    }
    Ok(())
}

fn determine_passes(isf: &isf::ParsedIsf) -> Vec<isf::Pass> {
    let mut passes = match &isf.header.PASSES {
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
    /// The state keeping its last frame; `None` for a transient buffer.
    pub persistent_state: Option<StateSpec<DtyImage>>,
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

fn collect_named_buffers(passes: &[isf::Pass]) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            // A TARGET several passes render into is one buffer, as its first
            // pass describes it.
            if named_buffers.iter().any(|buffer| buffer.name == *target) {
                continue;
            }
            let format = pass_output_format(pass);
            // ISF feedback is ping-pong: the buffer only ever reads 1 frame ago,
            // and starts transparent, the expected ISF cleared-buffer start.
            let persistent_state = (pass.PERSISTENT == Some(true)).then(|| {
                StateSpec::new(
                    StateId::named(target),
                    NonZeroUsize::MIN,
                    flat_color_initial(ColorValue::TRANSPARENT),
                )
            });
            named_buffers.push(NamedBuffer {
                name: target.clone(),
                format,
                persistent_state,
                has_custom_size: has_custom_size(pass),
            });
        }
    }
    named_buffers
}

/// The shader's declarations, but for the shared UBO's; the shared UBO's
/// fields fed by the builtins and the INPUTS; and the images bound in the
/// shared group.
fn build_shader_code(
    isf: &isf::ParsedIsf,
    combined_code: &str,
    files: &BTreeMap<String, FileOnDisk>,
    named_buffers: &[NamedBuffer],
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    graph: &mut IrGraph,
    id_scope: &str,
) -> Result<(ShaderCodeBuilder, GlslUniformBlock, Vec<SharedImageEntry>)> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniform_block = GlslUniformBlock::new();
    let mut shared_image_entries = Vec::<SharedImageEntry>::new();

    add_builtin_isf_uniforms(combined_code, id_scope, &mut uniform_block, graph)?;
    add_isf_variable_inputs(
        isf,
        input_producers,
        &mut code_builder,
        &mut uniform_block,
        graph,
    )?;

    add_isf_image_inputs(
        isf,
        input_producers,
        &mut code_builder,
        &mut shared_image_entries,
    )?;
    add_isf_audio_inputs(isf, &mut code_builder, &mut shared_image_entries, graph)?;
    add_imported_images(
        isf,
        files,
        &mut code_builder,
        &mut shared_image_entries,
        graph,
    )?;

    for buffer in named_buffers {
        code_builder.add_texture_2d(&buffer.name, PER_PASS_BIND_GROUP);
    }

    Ok((code_builder, uniform_block, shared_image_entries))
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

/// What each of an ISF's passes needs compiled - its compile, its module:
/// a fragment shader per pass, and a vertex shader per pass or one they
/// share.
pub(super) struct Passes<T> {
    pub fragment: Vec<T>,
    pub vertex: VertexShaders<T>,
}

pub(super) enum VertexShaders<T> {
    /// The default vertex shader, the same for every pass.
    Shared(Box<T>),
    /// A custom vertex shader, compiled per pass: it may read PASSINDEX or
    /// RENDERSIZE.
    PerPass(Vec<T>),
}

pub(super) type CompiledPasses = Passes<naga::Module>;

impl<T> Passes<T> {
    /// In pass order, stopping at the first error.
    fn try_map<U>(self, mut transform: impl FnMut(T) -> Result<U>) -> Result<Passes<U>> {
        Ok(Passes {
            fragment: self
                .fragment
                .into_iter()
                .map(&mut transform)
                .collect::<Result<_>>()?,
            vertex: match self.vertex {
                VertexShaders::Shared(shader) => {
                    VertexShaders::Shared(Box::new(transform(*shader)?))
                }
                VertexShaders::PerPass(shaders) => VertexShaders::PerPass(
                    shaders.into_iter().map(transform).collect::<Result<_>>()?,
                ),
            },
        })
    }

    fn map<U>(self, mut transform: impl FnMut(T) -> U) -> Passes<U> {
        Passes {
            fragment: self.fragment.into_iter().map(&mut transform).collect(),
            vertex: match self.vertex {
                VertexShaders::Shared(shader) => {
                    VertexShaders::Shared(Box::new(transform(*shader)))
                }
                VertexShaders::PerPass(shaders) => {
                    VertexShaders::PerPass(shaders.into_iter().map(transform).collect())
                }
            },
        }
    }
}

/// One GLSL -> naga compile of a pass's shader.
struct ShaderCompile {
    code: Arc<str>,
    stage: naga::ShaderStage,
    defines: naga::FastHashMap<String, String>,
}

impl ShaderCompile {
    fn run(self) -> Result<naga::Module> {
        glsl_to_naga_module(&self.code, self.stage, self.defines)
    }
}

impl Passes<ShaderCompile> {
    fn of(
        shader_code: &BuiltShaderCode,
        pass_count: usize,
        per_pass_render_size_field: &[String],
    ) -> Self {
        let per_pass = |code: &str, stage: naga::ShaderStage| {
            let code: Arc<str> = code.into();
            (0..pass_count)
                .map(|pass_index| {
                    let mut defines = naga::FastHashMap::default();
                    defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
                    defines.insert("__VERSION__".to_owned(), GLSL_VERSION.to_string());
                    defines.insert(
                        "RENDERSIZE".to_owned(),
                        per_pass_render_size_field[pass_index].clone(),
                    );
                    ShaderCompile {
                        code: code.clone(),
                        stage,
                        defines,
                    }
                })
                .collect()
        };

        Passes {
            fragment: per_pass(&shader_code.fragment, naga::ShaderStage::Fragment),
            vertex: if shader_code.has_custom_vertex_shader {
                VertexShaders::PerPass(per_pass(&shader_code.vertex, naga::ShaderStage::Vertex))
            } else {
                VertexShaders::Shared(Box::new(ShaderCompile {
                    code: shader_code.vertex.as_str().into(),
                    stage: naga::ShaderStage::Vertex,
                    defines: naga::FastHashMap::default(),
                }))
            },
        }
    }

    /// One after the other, on this thread.
    fn run_here(self) -> Result<CompiledPasses> {
        self.try_map(ShaderCompile::run)
    }

    /// Each on a Cpu slice of `task`, all started at once, then awaited in
    /// pass order: the first to fail, in that order, is the error.
    async fn run_in_slices(self, task: &TaskContext) -> Result<CompiledPasses> {
        let started = self.map(|compile| task.cpu(move || compile.run()));
        let mut fragment = Vec::with_capacity(started.fragment.len());
        for slice in started.fragment {
            fragment.push(slice.await??);
        }
        let vertex = match started.vertex {
            VertexShaders::Shared(slice) => VertexShaders::Shared(Box::new(slice.await??)),
            VertexShaders::PerPass(slices) => {
                let mut modules = Vec::with_capacity(slices.len());
                for slice in slices {
                    modules.push(slice.await??);
                }
                VertexShaders::PerPass(modules)
            }
        };
        Ok(Passes { fragment, vertex })
    }
}

/// The per-image sample, norm-pixel and pixel functions' names.
fn per_image_function_names(image: &str) -> [String; 3] {
    [
        sample_function_name(image),
        norm_pixel_function_name(image),
        pixel_function_name(image),
    ]
}

/// The range an audio texture's samples come in.
#[derive(Clone, Copy)]
pub(super) enum AudioRange {
    /// A raw waveform, centered around 0.5 when read.
    MinusOneToOne,
    /// FFT magnitudes, RMS volume: read as they are.
    ZeroToOne,
}

// =====================================================================
// ShaderCodeBuilder
// See `22-Unnamed UBO for ISF Inputs.md`
// =====================================================================

#[derive(Default)]
pub(super) struct ShaderCodeBuilder {
    texture_declarations: String,
    image_functions: String,
    image_names: Vec<String>,
    /// Next free binding per bind group. Bindings are allocated in declaration
    /// order; their concrete values only matter to the shader itself - the
    /// pipeline reflects them back. See `110-Bind Groups from Shader Reflection.md`.
    next_binding_per_group: HashMap<u32, u32>,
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

    fn add_texture_2d_declarations(&mut self, name: &str, group_index: u32) {
        let binding_texture = self.allocate_binding(group_index);
        let binding_sampler = self.allocate_binding(group_index);
        let texture_name = texture_binding_name(name);
        let sampler_name = sampler_binding_name(name);
        let sample = sample_function_name(name);

        // The texture's pixel size (`size_field_name`) is not declared here: it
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
vec4 {sample}(vec2 uv) {{
    return texture(sampler2D({texture_name}, {sampler_name}), uv);
}}
"
        );
    }

    /// Sampling functions for PASSES buffers and other textures rendered at a known size.
    /// No letterboxing - UVs map 1:1 to the texture.
    pub(super) fn add_texture_2d(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
        let size_name = size_field_name(name);
        let [sample, norm_pixel, pixel] = per_image_function_names(name);
        // Per-image functions for sampling with Y-flip. ISF coordinates
        // (isf_FragNormCoord, gl_FragCoord after the Y-flip hack) are in OpenGL
        // convention (Y=0 at bottom), but wgpu texture UV has Y=0 at top.
        // The bias overloads ignore the bias: the reference implementation (VVISF)
        // has no mipmaps, so GL ignores the bias there too.
        self.image_functions += &format!(
            r"
vec4 {norm_pixel}(vec2 coord) {{
    return {sample}(vec2(coord.x, 1.0 - coord.y));
}}
vec4 {norm_pixel}(vec2 coord, float bias) {{
    return {sample}(vec2(coord.x, 1.0 - coord.y));
}}
vec4 {pixel}(vec2 coord) {{
    return {sample}(vec2(coord.x, {size_name}.y - coord.y) / {size_name});
}}
vec4 {pixel}(vec2 coord, float bias) {{
    return {sample}(vec2(coord.x, {size_name}.y - coord.y) / {size_name});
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
    #[expect(
        dead_code,
        reason = "kept for a future aspect-ratio-fit opt-in, see the doc comment"
    )]
    pub(super) fn add_texture_2d_letterboxed(&mut self, name: &str, group_index: u32) {
        self.add_texture_2d_declarations(name, group_index);
        let size_name = size_field_name(name);
        let [sample, norm_pixel, pixel] = per_image_function_names(name);
        self.image_functions += &format!(
            r"
vec2 _coollab_letterbox_uv_{name}(vec2 norm_coord) {{
    float img_aspect = {size_name}.x / {size_name}.y;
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
vec4 {norm_pixel}(vec2 coord) {{
    vec2 uv = _coollab_letterbox_uv_{name}(coord);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) return vec4(0.0);
    return {sample}(vec2(uv.x, 1.0 - uv.y));
}}
vec4 {norm_pixel}(vec2 coord, float bias) {{
    return {norm_pixel}(coord);
}}
vec4 {pixel}(vec2 coord) {{
    return {norm_pixel}(coord / RENDERSIZE);
}}
vec4 {pixel}(vec2 coord, float bias) {{
    return {norm_pixel}(coord / RENDERSIZE);
}}
"
        );
    }

    /// Audio: reads the R channel, brought into 0..1 as `range` says, replicated
    /// to RGB. See `56-ISF Audio.md`.
    pub(super) fn add_texture_2d_audio(&mut self, name: &str, group_index: u32, range: AudioRange) {
        self.add_texture_2d_declarations(name, group_index);
        let size_name = size_field_name(name);
        let to_unit_range = match range {
            AudioRange::MinusOneToOne => " * 0.5 + 0.5",
            AudioRange::ZeroToOne => "",
        };
        let [sample, norm_pixel, pixel] = per_image_function_names(name);
        self.image_functions += &format!(
            r"
vec4 {norm_pixel}(vec2 coord) {{
    float v = {sample}(vec2(coord.x, 1.0 - coord.y)).r{to_unit_range};
    return vec4(v, v, v, 1.0);
}}
vec4 {norm_pixel}(vec2 coord, float bias) {{
    return {norm_pixel}(coord);
}}
vec4 {pixel}(vec2 coord) {{
    return {norm_pixel}(coord / {size_name});
}}
vec4 {pixel}(vec2 coord, float bias) {{
    return {pixel}(coord);
}}
"
        );
    }

    /// `variable_fields` are the shared UBO's fields declared by the builtins
    /// and the INPUTS.
    pub(super) fn build(
        mut self,
        mut fragment_unit: ast::TranslationUnit,
        custom_vertex_unit: Option<ast::TranslationUnit>,
        variable_fields: &str,
        output_render_size_fields: &[String],
    ) -> Result<BuiltShaderCode> {
        // Shared preamble: the single UBO, texture bindings, per-image functions.
        // Used by both fragment and custom vertex shaders.
        // Group 0 (shared): the UBO (variables + texture sizes + RENDERSIZE) + imported/input images
        // Group 1 (per-pass): named buffer textures only (no UBO)
        //
        // The UBO holds the INPUT/builtin uniforms, every texture's pixel size,
        // and every distinct output render size in one block (members are
        // global-scope identifiers, so the texture sizes, the output-size fields,
        // and variable reads stay unqualified). All of it is frame-constant. Each
        // pass reads its own size via a compile-time `#define RENDERSIZE <field>`.
        let shared_ubo_declaration = {
            let has_size_fields =
                !self.image_names.is_empty() || !output_render_size_fields.is_empty();
            if variable_fields.is_empty() && !has_size_fields {
                String::new() // No variables, no textures, no output sizes -> no block.
            } else {
                let binding = self.allocate_binding(SHARED_BIND_GROUP);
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
        let has_custom_vertex_shader = custom_vertex_unit.is_some();
        apply_image_passes(&mut fragment_unit, &self.image_names)?;
        let fragment_code = ast::emit(&fragment_unit);

        let (vertex_code, vertex_count) = match custom_vertex_unit {
            Some(mut vertex_unit) => {
                apply_image_passes(&mut vertex_unit, &self.image_names)?;
                // gl_Position is write-only in Vulkan/WGSL, but ISF vertex shaders read
                // it back after isf_vertShaderInit() sets it. Redirect to a readable
                // variable, then copy to gl_Position via the wrapper main() below.
                rename_vertex_main(&mut vertex_unit);
                let vertex_code = ast::emit(&vertex_unit);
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

/// Appends the whole compiled ISF `isf`, with its `vertex` shader and the
/// `files` its IMPORTED images name, into `graph` (UBOs, pipelines, one render
/// pass per PASS), returning the final pass's image, and what compiled
/// degraded (a pass reading a buffer no pass wrote yet this frame). `id_scope`
/// scopes the variable ids it declares. `input_producers` feeds each ISF
/// input, by name: every input of its [`signature_of`] needs one.
///
/// Its passes' shaders compile one after the other, on this thread: for an
/// ISF a node generates, which expands within a compile already running.
#[instrument(level = "debug", skip_all)]
pub(crate) fn add_isf_nodes(
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
    let (prepared, compiles) =
        prepare_isf_nodes(graph, isf, vertex, files, id_scope, input_producers)?;
    prepared.finish(graph, compiles.run_here()?, id_scope, input_producers)
}

/// [`add_isf_nodes`], its passes' shaders compiled in parallel, each on a
/// slice of `task`.
#[instrument(level = "debug", skip_all)]
pub(crate) async fn add_isf_nodes_in_slices(
    task: &TaskContext,
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf<'_>,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
    let (prepared, compiles) =
        prepare_isf_nodes(graph, isf, vertex, files, id_scope, input_producers)?;
    let compiled = compiles.run_in_slices(task).await?;
    prepared.finish(graph, compiled, id_scope, input_producers)
}

/// What [`add_isf_nodes`] adds before its passes' shaders compile, and what
/// it adds once they have.
struct PreparedIsf {
    passes: Vec<isf::Pass>,
    named_buffers: Vec<NamedBuffer>,
    render_size_fields: RenderSizeFields,
    uniform_block: GlslUniformBlock,
    shared_image_entries: Vec<SharedImageEntry>,
    vertex_count: u32,
}

/// Everything [`add_isf_nodes`] does up to its passes' shaders, and their
/// compiles.
fn prepare_isf_nodes(
    graph: &mut IrGraph,
    isf: &isf::ParsedIsf,
    vertex: Option<&str>,
    files: &BTreeMap<String, FileOnDisk>,
    id_scope: &str,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
) -> Result<(PreparedIsf, Passes<ShaderCompile>)> {
    // Parse each stage once and apply the foreign-GLSL fixes + ISF v1->v2 aliases. The
    // image-dependent passes (image-call expansion, sampler aliasing) run later in
    // `ShaderCodeBuilder::build`, once the image names are known.
    let fragment_unit = parse_and_adapt_isf_glsl(isf.code, naga::ShaderStage::Fragment)?;
    let custom_vertex_unit = vertex
        .map(|code| parse_and_adapt_isf_glsl(code, naga::ShaderStage::Vertex))
        .transpose()?;

    // Varyings (both old `varying` and modern `in type name;` declarations) require a vertex shader.
    if custom_vertex_unit.is_none() && has_varying_declarations(&fragment_unit) {
        return Err(user_error!(
            "this ISF shader uses varying variables, but has no vertex shader"
        )
        .fix("add a vertex shader named after the .fs file, with the .vs extension, beside it, then update the scene"));
    }

    // Preprocessed, comment-free source used only for keyword detection (TIME,
    // FRAMEINDEX, ...); the actual transforms run on the ASTs above.
    let combined_code = {
        let mut code = ast::emit(&fragment_unit);
        if let Some(vertex_unit) = &custom_vertex_unit {
            code.push('\n');
            code.push_str(&ast::emit(vertex_unit));
        }
        code
    };

    let passes = determine_passes(isf);
    let named_buffers = collect_named_buffers(&passes);
    // Which shared-UBO field each pass's RENDERSIZE reads (a compile-time fact),
    // plus the new output-size fields to add to the shared UBO.
    let render_size_fields = compute_render_size_fields(&passes);
    let output_render_size_field_names: Vec<String> = render_size_fields
        .output_fields
        .iter()
        .map(|(name, _)| name.clone())
        .collect();

    let (code_builder, uniform_block, shared_image_entries) = build_shader_code(
        isf,
        &combined_code,
        files,
        &named_buffers,
        input_producers,
        graph,
        id_scope,
    )?;

    let shader_code = code_builder.build(
        fragment_unit,
        custom_vertex_unit,
        &uniform_block.declarations,
        &output_render_size_field_names,
    )?;

    let compiles = Passes::of(
        &shader_code,
        passes.len(),
        &render_size_fields.per_pass_field,
    );
    let prepared = PreparedIsf {
        passes,
        named_buffers,
        render_size_fields,
        uniform_block,
        shared_image_entries,
        vertex_count: shader_code.vertex_count,
    };
    Ok((prepared, compiles))
}

impl PreparedIsf {
    fn finish(
        self,
        graph: &mut IrGraph,
        compiled_passes: CompiledPasses,
        id_scope: &str,
        input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    ) -> Result<(OutputPin<DtyImage>, Vec<Error>)> {
        let mut expansion = IsfExpansion::new(
            id_scope,
            &self.passes,
            &self.shared_image_entries,
            input_producers,
            graph,
        )?;

        // Built after the render-size expressions: the shared UBO's size fields reuse them.
        let shared_ubo = expansion.add_shared_ubo(
            self.uniform_block.producers,
            &self.render_size_fields.output_fields,
            // All passes compile from the same fragment source (only the PASSINDEX and
            // RENDERSIZE defines vary, and neither can alter declarations), so pass 0's
            // module serves for reflecting the UBO block's layout.
            &compiled_passes.fragment[0],
        )?;

        // TODO(ISF) debug option to print the graph and surface the output

        expansion.add_pass_nodes(
            compiled_passes,
            self.vertex_count,
            &self.named_buffers,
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
            verify_no_pass_index_in_directives("#if PASSINDEX == 0\nvoid main() {}\n#endif")
                .is_err()
        );
    }

    #[test]
    fn passindex_in_runtime_if_is_allowed() {
        // The spec-compliant usage: PASSINDEX in a runtime `if`, not a directive.
        assert!(
            verify_no_pass_index_in_directives("void main() { if (PASSINDEX == 0) {} }").is_ok()
        );
    }

    #[test]
    #[expect(
        clippy::field_reassign_with_default,
        reason = "the test changes one field at a time between assertions"
    )]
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
