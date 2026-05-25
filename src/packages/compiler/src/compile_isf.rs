use super::isf;
use crate::compiled_module::{CompiledModule, ModuleSignature};
use crate::error::*;
use crate::glsl_to_naga_module::{glsl_to_naga_module, naga_module_to_wgsl};
use runtime_desc::prelude::*;
use runtime_desc::wgpu;
use std::borrow::Cow;
use std::time::Duration;

/// Bind group index for the shared group (main UBO + input images/audio).
const SHARED_BIND_GROUP: u32 = 0;
/// Bind group index for the per-pass group (RENDERSIZE UBO + named buffer textures).
const PER_PASS_BIND_GROUP: u32 = 1;
use std::collections::HashMap;
use std::path::Path;
use tracing::instrument;
use utils::{format_base36, stable_hash_two_strings};
use variables::prelude::*;

/// Classification of the image-typed ISF inputs encountered during compilation.
/// Used to derive a `ModuleSignature` and the auxiliary-pin index list.
#[derive(Default)]
struct ImageInputClassification {
    /// Pin index of the input named `inputImage` (ISF Modifier convention).
    input_image_pin: Option<usize>,
    /// Pin index of the input named `startImage` (ISF Transition convention).
    start_image_pin: Option<usize>,
    /// Pin index of the input named `endImage` (ISF Transition convention).
    end_image_pin: Option<usize>,
    /// Pin indices of all other image inputs (auxiliary, user-configurable).
    auxiliary_image_pin_indices: Vec<usize>,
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
pub fn compile_isf(
    path_to_folder_containing_node: &Path,
    node_content: &str,
    isf_name: &str,
) -> Result<CompiledModule> {
    let mut graph_desc = RuntimeGraphDesc::default();
    let isf = isf::parse_isf(node_content)?;
    let base_name = isf_name.strip_suffix(".fs").unwrap_or(isf_name);

    let raw_custom_vertex_code =
        load_custom_vertex_shader(path_to_folder_containing_node, base_name)?;
    let (fragment_code, custom_vertex_code) =
        preprocess_isf_source(isf.code, raw_custom_vertex_code, base_name)?;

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
        &fragment_code,
        path_to_folder_containing_node,
        custom_vertex_code.as_deref(),
        &named_buffers,
        &mut graph_desc,
        isf_name,
    )?;

    let shader_code = code_builder.build(&fragment_code, custom_vertex_code.as_deref())?;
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

    let signature = match (input_image_pin, start_image_pin, end_image_pin) {
        (None, None, None) => ModuleSignature::Generator,
        (Some(input_image_pin), None, None) => ModuleSignature::Modifier { input_image_pin },
        (None, Some(from_image_pin), Some(to_image_pin)) => ModuleSignature::Transition {
            from_image_pin,
            to_image_pin,
        },
        (None, Some(_), None) => {
            return Err(format!(
                "ISF '{isf_name}': declares `startImage` without a matching `endImage` (ISF Transition convention requires both)"
            )
            .into());
        }
        (None, None, Some(_)) => {
            return Err(format!(
                "ISF '{isf_name}': declares `endImage` without a matching `startImage` (ISF Transition convention requires both)"
            )
            .into());
        }
        (Some(_), Some(_), None)
        | (Some(_), None, Some(_))
        | (Some(_), Some(_), Some(_)) => {
            return Err(format!(
                "ISF '{isf_name}': declares both `inputImage` and `startImage`/`endImage` inputs; these conventions are mutually exclusive (Modifier vs Transition)"
            )
            .into());
        }
    };

    Ok((signature, auxiliary_image_pin_indices))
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

/// Run all GLSL pre-processing passes on the fragment + (optional) vertex code.
///
/// The order matters: comments are stripped first because they can contain non-ASCII
/// characters (e.g. en-dash) that the byte-level text functions (`replace_keyword`,
/// `expand_single_pattern`) would corrupt and grow exponentially. See `26-Early Comment Stripping.md`.
fn preprocess_isf_source(
    raw_fragment_code: &str,
    raw_custom_vertex_code: Option<String>,
    base_name: &str,
) -> Result<(String, Option<String>)> {
    let fragment_code = strip_glsl_comments(raw_fragment_code);
    let custom_vertex_code = raw_custom_vertex_code.map(|code| strip_glsl_comments(&code));

    // ASCII check runs right after comment stripping, before any byte-level transform that would corrupt non-ASCII bytes.
    check_for_non_ascii(&fragment_code, "fragment")?;
    if let Some(vertex_code) = &custom_vertex_code {
        check_for_non_ascii(vertex_code, "vertex")?;
    }

    // vv_ -> isf_: some v2 shaders in the wild still use v1 naming. See `20-ISF Versions.md`.
    let fragment_code = isf_v1_to_v2_compat(&fragment_code);
    let custom_vertex_code = custom_vertex_code.map(|code| isf_v1_to_v2_compat(&code));

    // Strip bare `uniform` declarations (e.g. `uniform vec4 MOUSE;`).
    // naga rejects bare uniforms without layout(binding=X). ISF shaders sometimes declare them
    // but nothing is ever passed to them, so we replace with plain globals. See `39-Bare Uniform Stripping.md`.
    let fragment_code = strip_bare_uniforms(&fragment_code);
    let custom_vertex_code = custom_vertex_code.map(|code| strip_bare_uniforms(&code));

    // Varyings (both old `varying` and modern `in type name;` declarations) require a vertex shader.
    if custom_vertex_code.is_none() && has_varying_declarations(&fragment_code) {
        return Err(format!("This ISF shader uses varying variables but no vertex shader file ('{base_name}.vs') was found alongside it. ISF shaders that use varyings require a corresponding .vs file.").into());
    }

    Ok((fragment_code, custom_vertex_code))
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

/// Add system variables to the RuntimeGraphDesc.
/// Time and FrameIndex are per-ISF (created in build_shader_code), only Date and global_time_speed are global.
fn add_system_variables(graph_desc: &mut RuntimeGraphDesc) {
    graph_desc.add_variable(
        VariableId("/Exposed/date".to_owned()),
        NamedVariable {
            name: "Date".to_owned(),
            variable: Variable::Date(DateData::ZERO, DateMetadata::default()),
        },
    );
    graph_desc.add_variable(
        VariableId("/Exposed/global_time_speed".to_owned()),
        NamedVariable {
            name: "Global Time Speed".to_owned(),
            variable: Variable::Float(
                FloatData(1.0),
                FloatMetadata {
                    default: 1.0,
                    identity: None,
                    min: Some(0.0),
                    max: Some(100.0),
                    steps: None,
                },
            ),
        },
    );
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
    persistent_resource_idx: Option<ResourceIndex>, // Will be None for transient buffers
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
    fragment_code: &str,
    path_to_folder_containing_node: &Path,
    custom_vertex_code: Option<&str>,
    named_buffers: &[NamedBuffer],
    graph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> Result<ShaderCodeBuildOutput> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = Vec::<UniformDesc>::new();
    let mut shared_image_entries = Vec::<BindGroupEntryDesc>::new();

    let combined_code = {
        let mut code = fragment_code.to_owned();
        if let Some(vertex_code) = custom_vertex_code {
            code.push('\n');
            code.push_str(vertex_code);
        }
        code
    };

    add_builtin_isf_uniforms(
        &combined_code,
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

/// Add only built-in uniforms (TIME, TIMEDELTA, FRAMEINDEX, DATE) actually used by the shader.
///
/// Only emitting uniforms the shader uses avoids unnecessary cache invalidation: TIME changes
/// every frame, so a shader that doesn't reference it shouldn't re-render every frame.
///
/// TIMEDELTA, DATE, FRAMEINDEX and IMG_SIZE were introduced in the ISF v2 spec, but the official
/// implementation (VVISFKit) defines them for v1 too - so we do the same. See `20-ISF Versions.md`.
fn add_builtin_isf_uniforms(
    combined_code: &str,
    isf_name: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    let uses_time = contains_keyword(combined_code, "TIME");
    let uses_timedelta = contains_keyword(combined_code, "TIMEDELTA");
    if uses_time || uses_timedelta {
        let time_var_id = VariableId(format!(
            "Time@{}",
            format_base36(stable_hash_two_strings(isf_name, "TIME"))
        ));
        graph_desc.add_variable(
            time_var_id.clone(),
            NamedVariable {
                name: "Time".to_owned(),
                variable: Variable::Time(TimeData::ZERO, TimeMetadata::default()),
            },
        );
        if uses_timedelta {
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "TIMEDELTA",
                UniformSourceDesc::BlackboardVariable {
                    id: time_var_id.clone(),
                    field: Some(VariableField::Time(TimeField::DeltaTime)),
                },
            );
        }
        if uses_time {
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "TIME",
                UniformSourceDesc::BlackboardVariable {
                    id: time_var_id,
                    field: Some(VariableField::Time(TimeField::Time)),
                },
            );
        }
    }

    if contains_keyword(combined_code, "FRAMEINDEX") {
        let frame_index_var_id = VariableId(format!(
            "FrameIndex@{}",
            format_base36(stable_hash_two_strings(isf_name, "FRAMEINDEX"))
        ));
        graph_desc.add_variable(
            frame_index_var_id.clone(),
            NamedVariable {
                name: "Frame Index".to_owned(),
                variable: Variable::FrameIndex(FrameIndexData::ZERO, FrameIndexMetadata::default()),
            },
        );
        add_builtin_uniform(
            code_builder,
            uniforms,
            "int",
            "FRAMEINDEX",
            UniformSourceDesc::BlackboardVariable {
                id: frame_index_var_id,
                field: None,
            },
        );
    }

    if contains_keyword(combined_code, "DATE") {
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "DATE",
            UniformSourceDesc::BlackboardVariable {
                id: VariableId("/Exposed/date".to_owned()),
                field: None,
            },
        );
    }
}

fn add_isf_variable_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> HashMap<String, VariableId> {
    let mut var_name_in_code_to_var_id = HashMap::<String, VariableId>::new();
    for input in isf.meta.INPUTS.iter() {
        if !matches!(
            input.metadata,
            super::isf::Metadata::Image {}
                | super::isf::Metadata::Audio { .. }
                | super::isf::Metadata::AudioFFT { .. }
        ) {
            let (name_in_code, variable_id) =
                add_blackboard_variable(code_builder, input, uniforms, graph_desc, isf_name);
            var_name_in_code_to_var_id.insert(name_in_code, variable_id);
        }
    }
    var_name_in_code_to_var_id
}

/// Every ISF image input becomes an `InputPin` entry on `graph_desc`. The
/// linker is responsible for wiring each pin (or filling it with the magenta
/// debug signal via `finalize_for_runtime`). Returns a classification of which
/// pin (if any) matches the ISF naming conventions for Modifier / Transition
/// primaries; everything else is an auxiliary image input.
fn add_isf_image_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) -> ImageInputClassification {
    let mut classification = ImageInputClassification::default();
    for input in isf.meta.INPUTS.iter() {
        if matches!(input.metadata, super::isf::Metadata::Image {}) {
            let pin_index = graph_desc.add_input_pin(input.NAME.clone());
            shared_image_entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
                source: Texture2dSourceDesc::InputPin { pin_index },
                filter: wgpu::FilterMode::Linear,
            }));
            code_builder.add_texture_2d(&input.NAME, SHARED_BIND_GROUP, *shared_next_binding);
            *shared_next_binding += 3;

            match input.NAME.as_str() {
                "inputImage" => classification.input_image_pin = Some(pin_index),
                "startImage" => classification.start_image_pin = Some(pin_index),
                "endImage" => classification.end_image_pin = Some(pin_index),
                _ => classification.auxiliary_image_pin_indices.push(pin_index),
            }
        }
    }
    classification
}

/// Each audio input gets its own AudioCapture node (+ FFT node for audioFFT). They bind as
/// textures just like image inputs. See `56-ISF Audio.md`.
fn add_isf_audio_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) {
    for input in isf.meta.INPUTS.iter() {
        let (kind, max) = match &input.metadata {
            super::isf::Metadata::Audio { MAX } => {
                let max = MAX.map(|m| m as u32);
                // MAX=1 means "give me the volume" - see `61-Volume Node and FloatNumber.md`
                let kind = if max == Some(1) {
                    AudioNodeKind::Volume
                } else {
                    AudioNodeKind::Waveform
                };
                (kind, max)
            }
            super::isf::Metadata::AudioFFT { MAX } => (AudioNodeKind::Fft, MAX.map(|m| m as u32)),
            _ => continue,
        };
        add_audio_node(
            code_builder,
            &input.NAME,
            max,
            kind,
            shared_next_binding,
            shared_image_entries,
            graph_desc,
        );
    }
}

fn add_imported_images(
    isf: &isf::Isf,
    path_to_folder_containing_node: &Path,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) -> Result<()> {
    let Some(imported) = &isf.meta.IMPORTED else {
        return Ok(());
    };
    for kv in imported {
        // TODO(ISF) display error to isf dev if "path" is an absolute path
        let abs_path = path_to_folder_containing_node
            .join(Path::new(&kv.1.PATH))
            .canonicalize()
            .map_err(|e| {
                format!(
                    "IMPORTED image '{}': file '{}' not found relative to '{}': {e}",
                    kv.0,
                    kv.1.PATH,
                    path_to_folder_containing_node.display()
                )
            })?;
        add_image_node(
            code_builder,
            kv.0,
            format!("IMPORTED image '{}'", kv.0),
            abs_path,
            shared_next_binding,
            shared_image_entries,
            graph_desc,
        );
    }
    Ok(())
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

fn opengl_to_vulkan_compat(code: &str) -> String {
    let code = replace_keyword(code, "texture2D", "texture");
    replace_keyword(&code, "texture2DRect", "texture")
}

fn opengl_to_vulkan_compat_vertex(code: &str) -> String {
    let code = replace_keyword(code, "gl_VertexID", "gl_VertexIndex");
    replace_keyword(&code, "gl_InstanceID", "gl_InstanceIndex")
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
    code.lines()
        .any(|line| parse_varying(line.trim()).is_some())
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
// TODO(ISF): `bytes[i] as char` corrupts non-ASCII (doubles each byte per pass). Currently safe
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
fn expand_isf_image_calls(code: &str, image_names: &[String]) -> Result<String> {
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

/// GLSL only allows ASCII characters. Non-ASCII (e.g. smart quotes, accented letters)
/// would cause confusing errors from naga, so we detect them early with a clear message.
/// Should be called on comment-stripped code, since comments can legitimately contain non-ASCII.
fn check_for_non_ascii(code: &str, shader_kind: &str) -> Result<()> {
    for line in code.lines() {
        let Some(col) = line.bytes().position(|b| !b.is_ascii()) else {
            continue;
        };
        // `col` is the FIRST non-ASCII byte. In valid UTF-8 (guaranteed by &str),
        // a continuation byte is only ever preceded by a lead byte that is itself non-ASCII,
        // so this position is always a UTF-8 char boundary and `chars().next()` is always Some.
        let Some(char) = line[col..].chars().next() else {
            debug_assert!(false, "non-ASCII byte at non-char-boundary in valid UTF-8");
            continue;
        };
        return Err(format!(
            "Non-ASCII character '{char}' (U+{:04X}) in {shader_kind} shader. GLSL only supports ASCII.",
            char as u32,
        )
        .into());
    }
    Ok(())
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

/// Flip the Y coordinate in all `func_name(sampler, coord)` calls by wrapping the
/// second argument with `_coollab_flip_y(coord)`. This handles both direct sampler
/// references and indirect usage through function parameters.
///
/// Calls with 3+ args (e.g. with LOD bias) get the same treatment on the second arg.
// TODO(ISF): same `bytes[i] as char` issue as replace_keyword.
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
/// See `39-Bare Uniform Stripping.md`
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
                    // It's a uniform block - emit original lines unchanged
                    for (j, original_line) in pending_original_lines.iter().enumerate() {
                        if j > 0 {
                            result.push('\n');
                        }
                        result.push_str(original_line);
                    }
                } else {
                    // Bare uniform complete - emit joined without the `uniform` keyword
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
                .is_some_and(|c| !c.is_alphanumeric() && c != '_');
            if is_word_boundary && !rest.contains('{') {
                if trimmed.ends_with(';') {
                    // Single-line bare uniform - strip the keyword, preserve leading whitespace
                    let leading_whitespace = &line[..line.len() - line.trim_start().len()];
                    result.push_str(leading_whitespace);
                    result.push_str(rest.trim_start());
                    continue;
                }
                // Starts with `uniform` but no `;` yet - start accumulating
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

/// Returns the number of locations consumed by a GLSL matrix type.
/// `matCxR` = C columns, each consuming 1 location.
fn matrix_location_count(type_name: &str) -> Option<u32> {
    match type_name {
        "mat2" | "mat2x2" | "mat2x3" | "mat2x4" => Some(2),
        "mat3" | "mat3x3" | "mat3x2" | "mat3x4" => Some(3),
        "mat4" | "mat4x4" | "mat4x2" | "mat4x3" => Some(4),
        _ => None,
    }
}

/// Assigns explicit locations to all varying declarations (`in`/`out`).
/// Vulkan GLSL requires explicit `layout(location = N)` on all varyings (unlike OpenGL which auto-assigns).
/// prepend the location qualifier and advance the location counter by the right amount.
/// See `45-Matrix Varying Decomposition in naga.md`
/// Lines that already have a `layout(location` are left untouched.
/// Duplicate declarations (e.g. in both `#if`/`#else` branches) get the same locations.
fn assign_varying_locations(code: &str, start_location: u32) -> String {
    let mut result = String::with_capacity(code.len() * 2);
    let mut next_location = start_location;
    // Track already-assigned names so that duplicate declarations (e.g. in both #if branches)
    // get the same locations.
    let mut assigned: HashMap<String, u32> = HashMap::new(); // name -> location

    for line in code.lines() {
        let trimmed = line.trim();
        if let Some((qualifier, type_name, name, location_count)) = parse_varying(trimmed) {
            let location = *assigned.entry(name.clone()).or_insert_with(|| {
                let loc = next_location;
                next_location += location_count;
                loc
            });
            result.push_str(&format!(
                "layout(location = {location}) {qualifier} {type_name} {name};\n"
            ));
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }

    result
}

/// Parse a varying declaration line like `in vec2 left_coord;`, `in vec2 foo[5];`, or `in mat2 bar;`.
/// Skips lines that already have a `layout(location` prefix.
/// Returns (qualifier, type_name, name_with_array_suffix, location_count).
fn parse_varying(trimmed_line: &str) -> Option<(&str, &str, String, u32)> {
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
    let rest = rest.trim_end_matches(';').trim();
    if rest.is_empty() {
        return None;
    }

    // Check for array: name[N]
    if let Some(bracket_open) = rest.find('[') {
        let bracket_close = rest.find(']')?;
        if bracket_open >= bracket_close {
            return None;
        }
        let name = &rest[..bracket_open];
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let count: u32 = rest[bracket_open + 1..bracket_close].trim().parse().ok()?;
        if count == 0 {
            return None;
        }
        // Full declaration including array suffix: "name[N]"
        let name_with_array = format!("{name}[{count}]");
        // Each array element consumes locations based on its element type
        let per_element = matrix_location_count(type_name).unwrap_or(1);
        return Some((qualifier, type_name, name_with_array, count * per_element));
    }

    // Scalar or matrix varying
    if !rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let location_count = matrix_location_count(type_name).unwrap_or(1);
    Some((qualifier, type_name, rest.to_owned(), location_count))
}

const UBO_NAME: &str = "_coollab_UniformBufferObject";

fn create_ubo_node(
    isf_name: &str,
    module: &naga::Module,
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) -> RuntimeNodeIndex {
    let layout = ubo_layout(module, UBO_NAME);
    for (uniform, offset) in uniforms.iter_mut().zip(layout.offsets.iter()) {
        uniform.offset = *offset;
    }
    graph_desc.add_node(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
        label: Some(format!("Uniforms ({isf_name})")),
        size: layout.size,
        uniforms: std::mem::take(uniforms),
    }))
}

/// Groups passes by their render size expression pair and creates one RENDERSIZE UBO node per distinct pair.
/// Returns a map from expression pair key to the RuntimeNodeIndex of the RENDERSIZE UBO node.
fn create_render_size_ubo_nodes(
    isf_name: &str,
    passes: &[isf::Pass],
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph_desc: &mut RuntimeGraphDesc,
) -> HashMap<(Option<String>, Option<String>), RuntimeNodeIndex> {
    let mut render_size_ubo_nodes: HashMap<(Option<String>, Option<String>), RuntimeNodeIndex> =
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
        let node_idx = graph_desc.add_node(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
            label: Some(label),
            size: 8,
            uniforms: vec![UniformDesc {
                offset: 0,
                source: UniformSourceDesc::RenderSize(render_size_desc),
            }],
        }));
        render_size_ubo_nodes.insert(key, node_idx);
    }

    render_size_ubo_nodes
}

fn build_render_size_desc(
    pass: &isf::Pass,
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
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
                .unwrap(); // TODO(ISF) should return an error: the ISF author used a variable that was not declared in INPUT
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
    ubo_node_idx: Option<&RuntimeNodeIndex>,
    render_size_ubo_nodes: &HashMap<(Option<String>, Option<String>), RuntimeNodeIndex>,
    var_name_in_code_to_var_id: &HashMap<String, VariableId>,
    graph_desc: &mut RuntimeGraphDesc,
) -> Result<RuntimeNodeIndex> {
    // Initialize sources: persistent buffers always read from their PingPongRead side.
    // Transient buffers are not inserted yet - they use a Dummy color (magenta) until the pass that writes them.
    let mut named_buffer_sources: HashMap<String, Texture2dSourceDesc> = HashMap::new();
    for buffer in named_buffers {
        if let Some(resource_idx) = &buffer.persistent_resource_idx {
            named_buffer_sources.insert(
                buffer.name.clone(),
                Texture2dSourceDesc::PingPongRead {
                    resource_index: *resource_idx,
                },
            );
        }
    }

    let is_multi_pass = passes.len() > 1;
    let mut output_node_index: Option<RuntimeNodeIndex> = None;
    for (pass_index, ((pass, fragment_module), vertex_module)) in passes
        .iter()
        .zip(compiled_passes.fragment_modules)
        .zip(compiled_passes.vertex_modules)
        .enumerate()
    {
        // Build 2 bind groups per pass:
        // Group 0 (shared): main UBO (if any) + imported/input images
        let mut shared_entries = Vec::new();
        if let Some(ubo_node_idx) = ubo_node_idx {
            shared_entries.push(BindGroupEntryDesc::UniformBuffer {
                node_index: *ubo_node_idx,
            });
        }
        shared_entries.extend(shared_image_entries.iter().cloned());

        // Group 1 (per-pass): RENDERSIZE UBO + named buffer textures
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        let mut per_pass_entries = vec![BindGroupEntryDesc::UniformBuffer {
            node_index: render_size_ubo_nodes[&render_size_key],
        }];
        for buffer in named_buffers {
            let source = named_buffer_sources
                .get(&buffer.name)
                .cloned()
                .unwrap_or(Texture2dSourceDesc::rgba(1., 0., 1., 1.));
            // Persistent buffers at render size are read pixel-for-pixel, so Nearest avoids
            // interpolation artifacts (e.g. video_snake.fs blurriness). Buffers with a custom size
            // need Linear for proper scaling (e.g. MultiPassRendering at $WIDTH/16).
            let filter = if buffer.persistent_resource_idx.is_some() && !buffer.has_custom_size {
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
                .persistent_resource_idx
            {
                Some(ref resource_idx) => OutputTargetDesc::PingPongWrite {
                    resource_index: *resource_idx,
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
        let node_idx =
            graph_desc.add_node(RuntimeNodeDesc::RenderPass(Box::new(RtnRenderPassDesc {
                label: Some(label),
                pipeline: RenderPipelineDesc {
                    vertex_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(
                        &vertex_module,
                    )?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere
                    vertex_entry_point: Some("main"),
                    vertex_count,
                    fragment_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(
                        &fragment_module,
                    )?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere// TODO(ISF) if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                    fragment_entry_point: Some("main"),
                    bind_group_layouts: bind_group_layouts.to_vec(),
                },
                bind_groups,
                output_target,
                output_format,
                output_size,
            })));

        // Update named buffer sources for subsequent passes.
        // Both persistent and transient buffers use RuntimeNode here to create
        // a dependency edge ensuring correct execution order.
        // See `31-Persistent Buffer Multipass Ordering.md`
        if let Some(target) = &pass.TARGET {
            named_buffer_sources.insert(
                target.clone(),
                Texture2dSourceDesc::RuntimeNode { index: node_idx },
            );
        }

        output_node_index = Some(node_idx);
    }

    let output_node_index = output_node_index.ok_or("ISF must have at least one pass")?;

    // If the output pass has a custom render size, inject a Resize node to guarantee
    // the graph outputs an image at the requested render_size.
    // See `33-Resize Node in RuntimeGraph.md`
    let last_pass = passes.last().ok_or("ISF must have at least one pass")?;
    let has_custom_output_size = last_pass.WIDTH.is_some() || last_pass.HEIGHT.is_some();
    if has_custom_output_size {
        let resize_node_idx = graph_desc.add_node(RuntimeNodeDesc::ResizeToRenderSize(
            RtnResizeToRenderSizeDesc {
                label: Some(format!("'{isf_name}' Resize to render size")),
                input_node: output_node_index,
                behaviour: ResizeBehaviour {
                    placement: ResizePlacement::Fit,
                    filter: ResizeFilter::Linear,
                },
            },
        ));
        return Ok(resize_node_idx);
    }

    Ok(output_node_index)
}

// =====================================================================
// ShaderCodeBuilder
// See `22-Unnamed UBO for ISF Inputs.md`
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

/// Add a `LoadImage` runtime node sourcing `path`, plus the GLSL sampling
/// helpers, so the named ISF input/IMPORTED slot resolves to this image.
/// Uses 1:1 UV sampling (`add_texture_2d`); see `73-IMPORTED Image Sampling.md`.
fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    label: String,
    path: std::path::PathBuf,
    next_binding: &mut u32,
    entries: &mut Vec<BindGroupEntryDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    let node_idx = graph_desc.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some(label),
        path,
        is_hot_reloaded: false, // TODO(ISF) should be true? Or configurable? Or hot reloaded if in isf dev mode?
    }));
    entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
        source: Texture2dSourceDesc::RuntimeNode { index: node_idx },
        filter: wgpu::FilterMode::Linear,
    }));

    code_builder.add_texture_2d(name, SHARED_BIND_GROUP, *next_binding);
    *next_binding += 3;
}

#[derive(Clone, Copy)]
enum AudioNodeKind {
    Fft,
    Volume,
    Waveform,
}

fn add_audio_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    output_sample_count: Option<u32>,
    kind: AudioNodeKind,
    next_binding: &mut u32,
    entries: &mut Vec<BindGroupEntryDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    let default_input_duration = Duration::from_millis(100);
    let output_sample_count = output_sample_count.unwrap_or(256);

    let texture_node_idx = match kind {
        AudioNodeKind::Fft => {
            // For FFT: AudioInput passes through the full input window (no downsampling).
            // FFT operates on single-channel Buffer, so it's wrapped in PerChannel to handle
            // multi-channel audio automatically.
            let capture_idx = graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label: Some(format!("Audio input for '{name}'")),
                input_duration: default_input_duration,
                output_sample_count: None, // Pass all samples to the FFT node
            }));
            graph_desc.add_node(RuntimeNodeDesc::PerChannel(RtnPerChannelDesc {
                input_node: capture_idx,
                inner_node: Box::new(RuntimeNodeDesc::FFT(RtnFFTDesc {
                    label: Some(format!("FFT for '{name}'")),
                    input_node: capture_idx, // HACK(ISF): PerChannel will swap this with per-channel Buffer
                    output_sample_count,
                })),
            }))
        }
        AudioNodeKind::Volume => {
            // Use PerChannel(Volume) to compute RMS on each channel, producing a
            // 1-pixel-wide texture with one row per channel.
            let capture_idx = graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label: Some(format!("Audio input for '{name}'")),
                input_duration: default_input_duration,
                output_sample_count: None, // Pass all samples to the Volume node
            }));
            graph_desc.add_node(RuntimeNodeDesc::PerChannel(RtnPerChannelDesc {
                input_node: capture_idx,
                inner_node: Box::new(RuntimeNodeDesc::Volume(RtnVolumeDesc {
                    label: Some(format!("Volume for '{name}'")),
                    input_node: capture_idx, // HACK(ISF): PerChannel will swap this with per-channel Buffer
                })),
            }))
        }
        AudioNodeKind::Waveform => graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
            label: Some(format!("Audio input for '{name}'")),
            input_duration: default_input_duration,
            output_sample_count: Some(output_sample_count),
        })),
    };

    entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
        source: Texture2dSourceDesc::RuntimeNode {
            index: texture_node_idx,
        },
        filter: wgpu::FilterMode::Linear,
    }));
    match kind {
        AudioNodeKind::Fft | AudioNodeKind::Volume => {
            // FFT and volume values are already in 0..1 range, no centering needed.
            code_builder.add_texture_2d_audio_raw(name, SHARED_BIND_GROUP, *next_binding);
        }
        AudioNodeKind::Waveform => {
            // Raw waveform oscillates between -1 and 1, center around 0.5.
            code_builder.add_texture_2d_audio_waveform(name, SHARED_BIND_GROUP, *next_binding);
        }
    }
    *next_binding += 3;
}

/// Returns `(name_in_code, variable_id)` - the shader uses NAME in the code,
/// but the Blackboard uses a human-readable ID based on LABEL with a deterministic suffix
/// derived from the node name + variable name (so IDs are stable across recompilations).
/// See `64-Project Save-Load.md`.
fn add_blackboard_variable(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    uniforms: &mut Vec<UniformDesc>,
    rtgraph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> (String, VariableId) {
    let display_name = input.LABEL.as_ref().unwrap_or(&input.NAME).clone();
    let deterministic_suffix = format_base36(stable_hash_two_strings(isf_name, &input.NAME));
    let variable_id = VariableId(format!("{display_name}@{deterministic_suffix}"));

    let variable = conv(&input.metadata);
    let data_ref = variable.data();

    // See `40-Bool Input Global Variable.md`
    let (ubo_glsl_type, ubo_field_name) =
        if let Some((ubo_type, conversion_code)) = ubo_type_override(&data_ref) {
            let prefixed = format!("_coollab_ubo_{}", input.NAME);
            let converted = conversion_code.replace("{name}", &prefixed);
            code_builder.ubo_type_conversions += &format!(
                "{glsl_type} {name} = {converted};\n",
                glsl_type = glsl_type(&data_ref),
                name = input.NAME
            );
            (ubo_type, prefixed)
        } else {
            (glsl_type(&data_ref), input.NAME.clone())
        };
    code_builder.add_ubo_fields(format!("{ubo_glsl_type} {ubo_field_name};\n").as_str());

    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source: UniformSourceDesc::BlackboardVariable {
            id: variable_id.clone(),
            field: None,
        },
    });

    rtgraph_desc.add_variable(
        variable_id.clone(),
        NamedVariable {
            name: display_name,
            variable,
        },
    );

    (input.NAME.clone(), variable_id)
}

#[derive(Default)]
struct ShaderCodeBuilder {
    ubo_fields: String,
    texture_declarations: String,
    image_functions: String,
    image_names: Vec<String>,
    ubo_type_conversions: String, // Declarations for types whose GLSL type differs from UBO representation (e.g. bool stored as uint). See `40-Bool Input Global Variable.md`
}

impl ShaderCodeBuilder {
    fn add_ubo_fields(&mut self, line: &str) {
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
    fn add_texture_2d(&mut self, name: &str, group_index: u32, binding_start: u32) {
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
    fn add_texture_2d_letterboxed(&mut self, name: &str, group_index: u32, binding_start: u32) {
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
    fn add_texture_2d_audio_waveform(&mut self, name: &str, group_index: u32, binding_start: u32) {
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
    fn add_texture_2d_audio_raw(&mut self, name: &str, group_index: u32, binding_start: u32) {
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
vec2 _coollab_flip_y(vec2 coord) {{ return vec2(coord.x, 1.0 - coord.y); }}
{ubo_type_conversions}
"
        );

        // Build both shaders, applying OpenGL -> Vulkan GLSL compatibility replacements
        // and assigning explicit varying locations (required by Vulkan GLSL).
        let (fragment_code, vertex_code, vertex_count) = match custom_vertex_code {
            Some(vertex_code) => {
                let fragment_code = replace_keyword(fragment_code, "varying", "in");
                let fragment_code = assign_varying_locations(&fragment_code, 1); // location 0 is isf_FragNormCoord

                let vertex_code = replace_keyword(vertex_code, "varying", "out");
                let vertex_code = assign_varying_locations(&vertex_code, 1);
                let vertex_code = expand_isf_image_calls(&vertex_code, &self.image_names)?;
                let vertex_code = opengl_to_vulkan_compat(&vertex_code);
                let vertex_code = opengl_to_vulkan_compat_vertex(&vertex_code);

                // gl_Position is write-only in Vulkan/WGSL, but ISF vertex shaders
                // read it back after isf_vertShaderInit() sets it. Redirect all usage
                // to a readable variable, then copy to gl_Position via a wrapper main().
                let vertex_code = replace_keyword(&vertex_code, "gl_Position", "_isf_gl_Position");
                let vertex_code = replace_keyword(&vertex_code, "main", "_isf_user_main");
                (
                    fragment_code,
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
            None => (
                fragment_code.to_owned(),
                DEFAULT_VERTEX_SHADER.to_owned(),
                3,
            ),
        };
        let fragment_code = expand_isf_image_calls(&fragment_code, &self.image_names)?;
        let fragment_code = opengl_to_vulkan_compat(&fragment_code);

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
            has_custom_vertex_shader: custom_vertex_code.is_some(),
        })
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

fn glsl_type(data: &VariableDataRef) -> &'static str {
    match data {
        VariableDataRef::Float(_) | VariableDataRef::Time(_) => "float",
        VariableDataRef::Int(_) | VariableDataRef::Enum(_) | VariableDataRef::FrameIndex(_) => {
            "int"
        }
        VariableDataRef::Bool(_) | VariableDataRef::Event(_) => "bool",
        VariableDataRef::Vec2(_) => "vec2",
        VariableDataRef::Vec4(_) | VariableDataRef::Color(_) | VariableDataRef::Date(_) => "vec4",
    }
}

/// Returns `Some((glsl_type_in_ubo, glsl_conversion_code))` if the variable's
/// GLSL type differs from its UBO representation and needs a conversion.
/// `glsl_conversion_code` uses `{name}` as placeholder for the UBO field name.
fn ubo_type_override(data: &VariableDataRef) -> Option<(&'static str, &'static str)> {
    match data {
        VariableDataRef::Bool(_) | VariableDataRef::Event(_) => Some(("uint", "({name} != 0u)")),
        VariableDataRef::Float(_)
        | VariableDataRef::Int(_)
        | VariableDataRef::Enum(_)
        | VariableDataRef::Vec2(_)
        | VariableDataRef::Vec4(_)
        | VariableDataRef::Color(_)
        | VariableDataRef::Date(_)
        | VariableDataRef::Time(_)
        | VariableDataRef::FrameIndex(_) => None,
    }
}

// TODO(ISF) better name for that function
fn conv(meta: &isf::Metadata) -> Variable {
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
            Variable::Float(FloatData(metadata.default), metadata)
        }
        isf::Metadata::Bool { DEFAULT, IDENTITY } => {
            let metadata = BoolMetadata {
                default: DEFAULT.unwrap_or(BoolMetadata::default().default),
                identity: *IDENTITY,
            };
            Variable::Bool(BoolData(metadata.default), metadata)
        }
        isf::Metadata::Event {} => Variable::Event(EventData::default(), EventMetadata {}),
        isf::Metadata::Long {
            DEFAULT,
            IDENTITY,
            VALUES,
            LABELS,
        } => {
            let metadata = EnumMetadata {
                default: DEFAULT.unwrap_or(EnumMetadata::default().default),
                identity: *IDENTITY,
                values: VALUES // TODO(ISF) error if LABELS and VALUES don't have the same size
                    .iter()
                    .zip(LABELS.iter())
                    .map(|(value, label)| EnumValue {
                        as_int: *value,
                        as_string: label.clone(),
                    })
                    .collect(),
            };
            Variable::Enum(EnumData::new(metadata.default), metadata)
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
            Variable::Color(metadata.default, metadata)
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
            Variable::Vec2(Vec2Data(metadata.default), metadata)
        }
        isf::Metadata::Image {} => {
            // TODO(ISF) error, this function should not handle Image, they should be handled beforehand
            unimplemented!()
        }
        isf::Metadata::Audio { .. } | isf::Metadata::AudioFFT { .. } => {
            // Audio inputs are handled as texture nodes, not as blackboard variables.
            // This function should not be called for them.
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

    // =====================================================
    // User-defined texture function tests
    // =====================================================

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
    // Word-boundary text helpers
    // =====================================================

    #[test]
    fn replace_keyword_replaces_standalone_only() {
        assert_eq!(replace_keyword("foo bar foo", "foo", "X"), "X bar X");
    }

    #[test]
    fn replace_keyword_respects_word_boundaries() {
        // `foobar` should NOT be touched.
        assert_eq!(replace_keyword("foobar foo", "foo", "X"), "foobar X");
        assert_eq!(replace_keyword("foo barfoo", "foo", "X"), "X barfoo");
    }

    #[test]
    fn replace_keyword_at_start_and_end_of_string() {
        assert_eq!(replace_keyword("foo", "foo", "X"), "X");
        assert_eq!(replace_keyword("foo middle foo", "foo", "X"), "X middle X");
    }

    #[test]
    fn replace_keyword_empty_input_returns_empty() {
        assert_eq!(replace_keyword("", "foo", "X"), "");
    }

    #[test]
    fn is_word_char_handles_ascii_correctly() {
        assert!(is_word_char(b'a'));
        assert!(is_word_char(b'Z'));
        assert!(is_word_char(b'0'));
        assert!(is_word_char(b'_'));
        assert!(!is_word_char(b' '));
        assert!(!is_word_char(b'('));
        assert!(!is_word_char(b'.'));
    }

    // =====================================================
    // Paren and comma scanners
    // =====================================================

    #[test]
    fn find_matching_paren_simple() {
        let code = "f(x)";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), Some(3));
    }

    #[test]
    fn find_matching_paren_nested() {
        let code = "f(g(x), y)";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), Some(9));
    }

    #[test]
    fn find_matching_paren_unterminated_returns_none() {
        let code = "f(x";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), None);
    }

    #[test]
    fn first_top_level_arg_returns_only_arg() {
        assert_eq!(first_top_level_arg("uv"), "uv");
    }

    #[test]
    fn first_top_level_arg_splits_on_top_level_comma() {
        assert_eq!(first_top_level_arg("a, b"), "a");
    }

    #[test]
    fn first_top_level_arg_respects_nested_parens() {
        // The inner comma is inside parens; the split should be on the outer one.
        assert_eq!(
            first_top_level_arg("sampler2D(tex, samp), uv"),
            "sampler2D(tex, samp)"
        );
    }

    #[test]
    fn first_top_level_arg_trims_whitespace() {
        assert_eq!(first_top_level_arg("  a  , b"), "a");
    }

    #[test]
    fn find_top_level_comma_returns_top_level_position() {
        let bytes = b"a(b, c), d";
        let pos = find_top_level_comma(bytes);
        assert_eq!(pos, Some(7));
    }

    #[test]
    fn find_top_level_comma_none_when_no_top_level_comma() {
        assert_eq!(find_top_level_comma(b"a(b, c)"), None);
        assert_eq!(find_top_level_comma(b"abc"), None);
    }

    // =====================================================
    // Render-size variable extraction
    // =====================================================

    #[test]
    fn extract_render_size_variables_picks_up_width_height() {
        let (depends, vars) = extract_variables_used_in_expression("$WIDTH/2");
        assert!(depends);
        assert!(vars.is_empty());
    }

    #[test]
    fn extract_render_size_variables_picks_up_named_vars() {
        let (depends, vars) = extract_variables_used_in_expression("$scale * 2");
        assert!(!depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_dedupes_repeats() {
        let (_, vars) = extract_variables_used_in_expression("$scale * $scale + $offset");
        assert_eq!(vars, vec!["scale", "offset"]);
    }

    #[test]
    fn extract_render_size_variables_mixed() {
        let (depends, vars) = extract_variables_used_in_expression("floor($WIDTH/$scale)");
        assert!(depends);
        assert_eq!(vars, vec!["scale"]);
    }

    #[test]
    fn extract_render_size_variables_no_dollars() {
        let (depends, vars) = extract_variables_used_in_expression("floor(1.0 + 2.0)");
        assert!(!depends);
        assert!(vars.is_empty());
    }

    // =====================================================
    // Matrix / varying helpers
    // =====================================================

    #[test]
    fn matrix_location_count_known_types() {
        assert_eq!(matrix_location_count("mat2"), Some(2));
        assert_eq!(matrix_location_count("mat2x4"), Some(2));
        assert_eq!(matrix_location_count("mat3"), Some(3));
        assert_eq!(matrix_location_count("mat3x2"), Some(3));
        assert_eq!(matrix_location_count("mat4"), Some(4));
        assert_eq!(matrix_location_count("mat4x3"), Some(4));
    }

    #[test]
    fn matrix_location_count_returns_none_for_non_matrix() {
        assert_eq!(matrix_location_count("vec3"), None);
        assert_eq!(matrix_location_count("float"), None);
        assert_eq!(matrix_location_count("mat5"), None);
    }

    #[test]
    fn parse_varying_recognises_in_vec2() {
        let parsed = parse_varying("in vec2 left_coord;").unwrap();
        let (qualifier, type_name, name, count) = parsed;
        assert_eq!(qualifier, "in");
        assert_eq!(type_name, "vec2");
        assert_eq!(name, "left_coord");
        assert_eq!(count, 1);
    }

    #[test]
    fn parse_varying_recognises_out_with_array() {
        let parsed = parse_varying("out vec3 foo[5];").unwrap();
        let (qualifier, type_name, name, _count) = parsed;
        assert_eq!(qualifier, "out");
        assert_eq!(type_name, "vec3");
        // The trailing `[5]` is kept on the name.
        assert!(name.contains("foo"));
    }

    #[test]
    fn parse_varying_matrix_consumes_multiple_locations() {
        let parsed = parse_varying("in mat2 m;").unwrap();
        let (_, _, _, count) = parsed;
        assert_eq!(count, 2);
        let parsed = parse_varying("in mat4 m;").unwrap();
        let (_, _, _, count) = parsed;
        assert_eq!(count, 4);
    }

    #[test]
    fn parse_varying_skips_already_located_lines() {
        assert!(parse_varying("layout(location = 0) in vec2 uv;").is_none());
        assert!(parse_varying("layout (location = 1) in vec2 uv;").is_none());
    }

    #[test]
    fn parse_varying_returns_none_for_non_varying_line() {
        assert!(parse_varying("void main() {}").is_none());
        assert!(parse_varying("uniform vec4 foo;").is_none());
    }

    #[test]
    fn assign_varying_locations_numbers_sequentially() {
        let input = "in vec2 a;\nin vec3 b;\nin vec4 c;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in vec2 a;"));
        assert!(output.contains("layout(location = 1) in vec3 b;"));
        assert!(output.contains("layout(location = 2) in vec4 c;"));
    }

    #[test]
    fn assign_varying_locations_dedupes_repeated_names() {
        // Same name in two branches should get the same location.
        let input = "in vec2 a;\nin vec2 a;\nin vec2 b;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in vec2 a;"));
        assert!(output.contains("layout(location = 1) in vec2 b;"));
    }

    #[test]
    fn assign_varying_locations_increments_by_matrix_size() {
        let input = "in mat2 m;\nin vec2 v;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in mat2 m;"));
        // m takes 2 locations, so v lands at 2.
        assert!(output.contains("layout(location = 2) in vec2 v;"));
    }

    #[test]
    fn has_varying_declarations_detects_in_keyword() {
        assert!(has_varying_declarations("in vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_detects_varying_keyword() {
        assert!(has_varying_declarations("varying vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_returns_false_for_no_varying() {
        assert!(!has_varying_declarations("uniform vec4 foo;"));
        assert!(!has_varying_declarations("void main() { }"));
    }
}
