use super::compile::{
    SHARED_BIND_GROUP, norm_pixel_function_name, pixel_function_name, sample_function_name,
    size_field_name,
};
use super::glsl_transforms::{apply_image_passes, rename_vertex_main};
use super::pass_nodes::SHARED_UBO_NAME;
use shader_utils::{
    InitializerScope, alias_images_as_samplers, ast, image_read_stubs_glsl, sampler_binding_name,
    texture_2d_declarations, texture_binding_name,
};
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

/// What the fragment stage writes `gl_FragColor` into: a name a slot id can be, so the image
/// its pass renders is known to be in its target's encoding (`ProducedEncoding::SameAs` its
/// attachment).
const FRAGMENT_OUTPUT: &str = "isf_frag_color";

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

/// The global a value INPUT is read through, from its uniform field: as it is stored, or
/// converted where the shader sees another type (a bool stored as a uint).
pub(super) struct ValueGlobal {
    pub glsl_type: String,
    /// The INPUT's name, which the shader reads.
    pub name: String,
    /// The expression reading it from its uniform field.
    pub read_expression: String,
}

impl ValueGlobal {
    /// Its declaration, initialized from its uniform field.
    pub fn initialized_declaration(&self) -> String {
        format!(
            "{} {} = {};\n",
            self.glsl_type, self.name, self.read_expression
        )
    }

    /// Its declaration alone, which [`Self::assignment`] then sets.
    pub fn declaration(&self) -> String {
        format!("{} {};\n", self.glsl_type, self.name)
    }

    pub fn assignment(&self) -> String {
        format!("{} = {};\n", self.name, self.read_expression)
    }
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
    /// The global each value INPUT is read through. See `40-Bool Input Global Variable.md`.
    pub(super) value_globals: Vec<ValueGlobal>,
    /// The stubs of the read functions of the images the fragment stage reads as functions
    /// (`shader_utils::image_read_stubs_glsl`), which its pass replaces.
    read_function_stubs: String,
    /// Those of them some read of which reads their texture ([`Self::add_texture_read_by_the_code`]).
    textures_read_by_the_code: Vec<String>,
    /// Their textures and samplers, which only the fragment stage declares: the vertex stage
    /// reads none of the images read as functions.
    textures_read_by_the_code_declarations: String,
}

impl ShaderCodeBuilder {
    /// The image `name` is read through its read functions: declares their stubs in the
    /// fragment stage, and no texture.
    pub(super) fn add_function_read(&mut self, name: &str) {
        self.read_function_stubs += &image_read_stubs_glsl(name);
    }

    /// The image `name`, read as a function ([`Self::add_function_read`]), is also read by the
    /// code as a texture, which its pass binds to what is wired in: declares that texture and its
    /// sampler in the group `group_index`, the fragment stage's reads of the image reading them.
    pub(super) fn add_texture_read_by_the_code(&mut self, name: &str, group_index: u32) {
        let binding_texture = self.allocate_binding(group_index);
        let binding_sampler = self.allocate_binding(group_index);
        self.textures_read_by_the_code_declarations +=
            &texture_2d_declarations(name, group_index, binding_texture, binding_sampler);
        self.textures_read_by_the_code.push(name.to_owned());
    }

    /// The stubs of the read functions of the images read as functions
    /// ([`Self::add_function_read`]).
    pub(super) fn read_function_stubs(&self) -> &str {
        &self.read_function_stubs
    }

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
        self.texture_declarations +=
            &texture_2d_declarations(name, group_index, binding_texture, binding_sampler);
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
        let value_global_declarations: String = (self.value_globals.iter())
            .map(ValueGlobal::initialized_declaration)
            .collect();
        let shared_preamble = format!(
            r"
{shared_ubo_declaration}
{texture_declarations}
{image_functions}
{value_global_declarations}
"
        );

        // The image-dependent ISF passes (the generic fixes already ran in
        // `parse_and_adapt_isf_glsl`).
        let has_custom_vertex_shader = custom_vertex_unit.is_some();
        apply_image_passes(&mut fragment_unit, &self.image_names)?;
        alias_images_as_samplers(
            &mut fragment_unit,
            &self.textures_read_by_the_code,
            InitializerScope::ExcludesDeclaredNames,
        );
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
        let read_function_stubs = &self.read_function_stubs;
        let textures_read_by_the_code = &self.textures_read_by_the_code_declarations;
        let fragment = format!(
            "\
layout(location = 0) in vec2 isf_FragNormCoord;
layout(location = 0) out vec4 {FRAGMENT_OUTPUT};
#define gl_FragColor {FRAGMENT_OUTPUT}
#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw)
{shared_preamble}
{textures_read_by_the_code}
{read_function_stubs}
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
