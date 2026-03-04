use super::isf;
use crate::error::*;
use crate::glsl_to_naga_module::glsl_to_naga_module;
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
    path_to_folder_containing_node: &'a Path,
    node_content: &'a str,
    isf_name: &str,
    set_variable: impl Fn(/*variable_id: */ String, Variable),
) -> Result<(RuntimeGraphDesc, RuntimeNodeId)> {
    let isf = isf::parse_isf(node_content)?;
    let mut rtgraph_builder = RuntimeGraphDescBuilder::default();

    let passes = determine_passes(&isf);
    let named_buffers = collect_named_buffers(isf_name, &passes, &mut rtgraph_builder);
    let placeholder_node_id = rtgraph_builder.add(RuntimeNodeDesc::Transparent(
        RtnTransparentDesc { label: None },
    ));

    let (code_builder, bind_group_layouts, mut uniforms, imported_image_bind_groups) =
        build_shader_code(
            &isf,
            path_to_folder_containing_node,
            &named_buffers,
            &mut rtgraph_builder,
            &set_variable,
        );

    let shader_code = code_builder.build(isf.code);
    println!("{shader_code}"); // TODO print shader code only when there is a compilation error of the shader

    // Build mapping from ISF expression name (NAME) to blackboard variable ID.
    // Currently these are the same, but may diverge in the future.
    // TODO should be built as we build the VariableDesc, to avoid duplicating the logic of what the id of the variable is
    let var_name_in_code_to_var_id: HashMap<String, String> = isf
        .meta
        .INPUTS
        .iter()
        .map(|input| (input.NAME.clone(), input.NAME.clone()))
        .collect();

    let modules = compile_passes(&shader_code, passes.len())?;
    let ubo_node_id =
        create_ubo_node(isf_name, &modules[0], &mut uniforms, &mut rtgraph_builder);
    let render_size_ubo_nodes = create_render_size_ubo_nodes(
        isf_name,
        &passes,
        &var_name_in_code_to_var_id,
        &mut rtgraph_builder,
    );

    let output_node_id = create_pass_nodes(
        isf_name,
        &passes,
        modules,
        &named_buffers,
        &imported_image_bind_groups,
        &bind_group_layouts,
        &ubo_node_id,
        &render_size_ubo_nodes,
        &var_name_in_code_to_var_id,
        &placeholder_node_id,
        &mut rtgraph_builder,
    );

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
}

fn pass_output_format(pass: &isf::Pass) -> wgpu::TextureFormat {
    if pass.FLOAT == Some(true) {
        wgpu::TextureFormat::Rgba32Float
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
            });
        }
    }
    named_buffers
}

fn build_shader_code(
    isf: &isf::Isf,
    path_to_folder_containing_node: &Path,
    named_buffers: &[NamedBuffer],
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
    set_variable: &impl Fn(String, Variable),
) -> (
    ShaderCodeBuilder,
    Vec<BindGroupLayoutDesc>,
    Vec<UniformDesc>,
    Vec<BindGroupDesc>,
) {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut bind_group_layouts = Vec::<BindGroupLayoutDesc>::new();
    let mut uniforms = Vec::<UniformDesc>::new();
    let mut imported_image_bind_groups: Vec<BindGroupDesc> = Vec::new();

    // Defines
    code_builder.add_define("#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw)\n"); // HACK(Jules F) To make sure gl_FragCoord matches the OpenGL convention that ISF shaders will expect
    code_builder.add_define("#define isf_FragNormCoord (gl_FragCoord.xy / RENDERSIZE)\n");

    // Built-in uniforms (RENDERSIZE is handled separately as its own UBO)
    add_builtin_uniform(
        &mut code_builder,
        &mut uniforms,
        "float",
        "delta_time",
        "TIMEDELTA",
        UniformSourceDesc::RuntimeInternalVariable {
            id: "delta_time".to_owned(),
        },
    );
    add_builtin_uniform(
        &mut code_builder,
        &mut uniforms,
        "int",
        "frame_index",
        "FRAMEINDEX",
        UniformSourceDesc::RuntimeInternalVariable {
            id: "frame_index".to_owned(),
        },
    );
    add_builtin_uniform(
        &mut code_builder,
        &mut uniforms,
        "float",
        "time",
        "TIME",
        UniformSourceDesc::BlackboardVariable {
            id: "/Coollab/time".to_owned(),
        },
    );

    // ISF inputs (images and user variables)
    for input in isf.meta.INPUTS.iter() {
        match input.metadata {
            super::isf::Metadata::Image {} => {
                // TODO display error to isf dev if "path" is an absolute path
                let abs_path = path_to_folder_containing_node
                    .join(Path::new("../testpattern-1.png")) // TODO should be adding a texture 2D from a RuntimeNode instead
                    .canonicalize()
                    .unwrap(); // Will return an error if the file does not exist
                add_image_node(
                    &mut code_builder,
                    &input.NAME,
                    format!("INPUT image '{}'", input.NAME),
                    abs_path,
                    &mut bind_group_layouts,
                    &mut imported_image_bind_groups,
                    rtgraph_builder,
                );
            }
            _ => {
                add_blackboard_variable(&mut code_builder, input, &mut uniforms, set_variable);
            }
        }
    }

    // IMPORTED images
    if let Some(imported) = &isf.meta.IMPORTED {
        for kv in imported {
            // TODO display error to isf dev if "path" is an absolute path
            let abs_path = path_to_folder_containing_node
                .join(Path::new(&kv.1.PATH))
                .canonicalize()
                .unwrap(); // Will return an error if the file does not exist
            add_image_node(
                &mut code_builder,
                kv.0,
                format!("IMPORTED image '{}'", kv.0),
                abs_path,
                &mut bind_group_layouts,
                &mut imported_image_bind_groups,
                rtgraph_builder,
            );
        }
    }

    // Named buffer texture declarations (same bind group index across all passes, source varies per pass)
    for buffer in named_buffers {
        let bind_group_idx = bind_group_layouts.len();
        bind_group_layouts.push(BindGroupLayoutDesc::Texture2D);
        code_builder.add_texture_2d(&buffer.name, bind_group_idx);
    }

    // UBO bind group layout // TODO i think it must be last? To match the fact that is has the last index in the shader code
    bind_group_layouts.push(BindGroupLayoutDesc::UniformBuffer);
    // RENDERSIZE UBO bind group layout
    bind_group_layouts.push(BindGroupLayoutDesc::UniformBuffer);

    (
        code_builder,
        bind_group_layouts,
        uniforms,
        imported_image_bind_groups,
    )
}

fn compile_passes(shader_code: &str, num_passes: usize) -> Result<Vec<naga::Module>> {
    (0..num_passes)
        .map(|pass_index| {
            let mut defines = naga::FastHashMap::default();
            defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
            glsl_to_naga_module(shader_code, naga::ShaderStage::Fragment, defines)
        })
        .collect()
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
    modules: Vec<naga::Module>,
    named_buffers: &[NamedBuffer],
    imported_image_bind_groups: &[BindGroupDesc],
    bind_group_layouts: &[BindGroupLayoutDesc],
    ubo_node_id: &RuntimeNodeId,
    render_size_ubo_nodes: &HashMap<(Option<String>, Option<String>), RuntimeNodeId>,
    var_name_in_code_to_var_id: &HashMap<String, String>,
    placeholder_node_id: &RuntimeNodeId,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> RuntimeNodeId {
    // Initialize sources: persistent buffers always read from their PingPongRead side.
    // Transient buffers are not inserted yet — they use the placeholder until the pass that writes them.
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

    let placeholder_source = Texture2dSourceDesc::RuntimeNode {
        id: placeholder_node_id.clone(),
    };

    let is_multi_pass = passes.len() > 1;
    let mut output_node_id = placeholder_node_id.clone(); // Will be overwritten by the last pass
    for (pass_index, (pass, module)) in passes.iter().zip(modules).enumerate() {
        // Build per-pass bind groups
        let mut bind_groups: Vec<BindGroupDesc> = Vec::new();
        // - Imported images (shared by all passes)
        bind_groups.extend(imported_image_bind_groups.iter().cloned());
        // - Named buffers (per-pass sources)
        for buffer in named_buffers {
            let source = named_buffer_sources
                .get(&buffer.name)
                .unwrap_or(&placeholder_source);
            bind_groups.push(BindGroupDesc::Texture2d(Texture2dDesc {
                source: source.clone(),
            }));
        }
        // - Main UBO (shared by all passes)
        bind_groups.push(BindGroupDesc::UniformBuffer {
            node_id: ubo_node_id.clone(),
        });
        // - RENDERSIZE UBO (per distinct expression pair)
        let render_size_key = (pass.WIDTH.clone(), pass.HEIGHT.clone());
        bind_groups.push(BindGroupDesc::UniformBuffer {
            node_id: render_size_ubo_nodes[&render_size_key].clone(),
        });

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
        let node_id =
            rtgraph_builder.add(RuntimeNodeDesc::FullscreenShader(RtnFullscreenShaderDesc {
                label: Some(label),
                pipeline: FullscreenPipelineDesc {
                    fragment_source: ShaderSource::Naga(Cow::Owned(module)), // TODO if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                    entry_point: Some("main"),
                    bind_group_layouts: bind_group_layouts.to_vec(),
                },
                bind_groups,
                output_target,
                output_format,
                output_size,
            }));

        // Update named buffer sources for subsequent passes
        if let Some(target) = &pass.TARGET
            && let Some(buffer) = named_buffers.iter().find(|b| b.name == *target)
            && buffer.persistent_resource_id.is_none()
        {
            // Transient buffer: subsequent passes read from this node's output
            named_buffer_sources.insert(
                target.clone(),
                Texture2dSourceDesc::RuntimeNode {
                    id: node_id.clone(),
                },
            );
        }
        // else: Persistent buffer: mapping stays as PingPongRead

        output_node_id = node_id;
    }

    output_node_id
}

// =====================================================================
// ShaderCodeBuilder
// =====================================================================

fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    glsl_type: &str,
    glsl_name: &str,
    isf_name: &str,
    source: UniformSourceDesc,
) {
    let prefix = "_isfbuiltin_"; // Prefix the glsl name of the variable to make sure it won't conflict with an INPUT variable of the ISF
    code_builder.add_ubo_fields(&format!("{glsl_type} {prefix}{glsl_name};\n"));
    code_builder.add_define(&format!(
        "#define {isf_name} _coollab_ubo.{prefix}{glsl_name}\n"
    ));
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
    bind_group_layouts: &mut Vec<BindGroupLayoutDesc>,
    imported_image_bind_groups: &mut Vec<BindGroupDesc>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) {
    let node_id = rtgraph_builder.add(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some(label),
        path,
        is_hot_reloaded: false, // TODO should be true? Or configurable? Or hot reloaded if in isf dev mode?
    }));
    let bind_group_idx = bind_group_layouts.len();
    imported_image_bind_groups.push(BindGroupDesc::Texture2d(Texture2dDesc {
        source: Texture2dSourceDesc::RuntimeNode { id: node_id },
    }));
    bind_group_layouts.push(BindGroupLayoutDesc::Texture2D);
    code_builder.add_texture_2d(name, bind_group_idx);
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

    code_builder.add_ubo_fields(
        format!(
            "{glsl_type} {name};\n",
            glsl_type = variable.content.glsl_type_as_string(),
            name = input.NAME
        )
        .as_str(),
    );

    code_builder.add_define(
        format!(
            "#define {name} ({value})\n", // We can't declare a variable in global scope since it depends on a uniform, so instead we use a define
            name = input.NAME,
            value = variable
                .content
                .eval_uniform_in_glsl(format!("_coollab_ubo.{}", input.NAME).as_str())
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
    defines: String,
    imported_image_declarations: String,
    texture_declarations: String,
    img_norm_pixel_switch_cases: String,
    img_pixel_switch_cases: String,
    img_size_switch_cases: String,
    image_count: u32,
}

impl ShaderCodeBuilder {
    fn add_ubo_fields(&mut self, line: &str) {
        self.ubo_fields += line;
    }

    fn add_define(&mut self, line: &str) {
        self.defines += line;
    }

    fn add_texture_2d(&mut self, name: &str, bind_group_idx: usize) {
        let image_count = &self.image_count;

        self.imported_image_declarations += &format!("const int {name} = {image_count};\n");
        self.texture_declarations += &format!(
            r"
layout(set = {bind_group_idx}, binding = 0) uniform texture2D {name}CoollabTexture;
layout(set = {bind_group_idx}, binding = 1) uniform sampler {name}CoollabSampler;
layout(set = {bind_group_idx}, binding = 2) uniform vec2 {name}CoollabSize;"
        );
        self.img_norm_pixel_switch_cases += &format!(
            r"
case {name}:
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), coord);
    "
        );
        self.img_pixel_switch_cases += &format!(
            r"
case {name}:
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), coord / {name}CoollabSize);
    "
        );
        self.img_size_switch_cases += &format!(
            r"
case {name}:
    return {name}CoollabSize;
    "
        );
        self.image_count += 1;
    }

    pub fn build(self, isf_code: &str) -> String {
        let ubo_fields = &self.ubo_fields;
        let defines = &self.defines;
        let texture_declarations = &self.texture_declarations;
        let imported_image_declarations = &self.imported_image_declarations;
        let img_norm_pixel_switch_cases = &self.img_norm_pixel_switch_cases;
        let img_pixel_switch_cases = &self.img_pixel_switch_cases;
        let img_size_switch_cases = &self.img_size_switch_cases;

        let ubo_set_index = self.image_count;
        let render_size_ubo_set_index = ubo_set_index + 1;
        let input_declarations = format!(
            r"
layout (set = {ubo_set_index}, binding = 0) uniform {UBO_NAME} {{
    {ubo_fields}
}} _coollab_ubo;
layout (set = {render_size_ubo_set_index}, binding = 0) uniform _coollab_RenderSizeUBO {{
    vec2 _isfbuiltin_render_size;
}} _coollab_render_size_ubo;
#define RENDERSIZE _coollab_render_size_ubo._isfbuiltin_render_size
{defines}
"
        );
        let image_declarations = if self.image_count == 0 {
            String::new() // TODO(Error) make a clear error message if the code contains a call IMG_NORM_PIXEL but has no images defined (otherwise they will get a weird error that IMG_NORM_PIXEL is not defined and not realize that the real problem is that they have not defined an image
        } else {
            // TODO using a switch in the shader might not be ideal for performance
            format!(
                r"
{texture_declarations}
{imported_image_declarations}
vec4 IMG_NORM_PIXEL(int name_idx, vec2 coord)
{{
    switch(name_idx){{
        {img_norm_pixel_switch_cases}
    }}
    return vec4(0.0);
}}

vec4 IMG_PIXEL(int name_idx, vec2 coord)
{{
    switch(name_idx){{
        {img_pixel_switch_cases}
    }}
    return vec4(0.0);
}}

vec2 IMG_SIZE(int name_idx)
{{
    switch(name_idx){{
        {img_size_switch_cases}
    }}
    return vec2(0.0);
}}

#define IMG_NORM_THIS_PIXEL(name_idx) IMG_NORM_PIXEL(name_idx, isf_FragNormCoord)
#define IMG_THIS_NORM_PIXEL(name_idx) IMG_NORM_THIS_PIXEL(name_idx)
#define IMG_THIS_PIXEL(name_idx) IMG_PIXEL(name_idx, gl_FragCoord.xy)
"
            )
        };

        format!(
            r"out vec4 gl_FragColor;
{input_declarations}
{image_declarations}

{isf_code}"
        )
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
