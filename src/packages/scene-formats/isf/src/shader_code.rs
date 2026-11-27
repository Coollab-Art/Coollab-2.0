use super::compile::{
    SHARED_BIND_GROUP, norm_pixel_function_name, pixel_function_name, sample_function_name,
    sampler_binding_name, size_field_name, texture_binding_name,
};
use super::glsl_transforms::{apply_image_passes, rename_vertex_main};
use super::pass_nodes::SHARED_UBO_NAME;
use shader_utils::ast;
use std::collections::HashMap;
use utils::Result;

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
