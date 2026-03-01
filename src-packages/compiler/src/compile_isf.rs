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
    set_variable: impl Fn(/*variable_id: */ String, Variable),
) -> Result<(RuntimeGraphDesc, RuntimeNodeId)> {
    let isf = isf::parse_isf(node_content)?;
    let mut rtgraph_builder = RuntimeGraphDescBuilder::default();

    let passes = determine_passes(&isf);
    let named_buffers = collect_named_buffers(&passes, &mut rtgraph_builder);
    let placeholder_node_id = rtgraph_builder.add(RuntimeNodeDesc::Transparent);

    let (code_builder, bind_group_layouts, mut uniforms, imported_image_bind_groups) =
        build_shader_code(
            &isf,
            path_to_folder_containing_node,
            &named_buffers,
            &mut rtgraph_builder,
            &set_variable,
        );

    let shader_code = code_builder.build(isf.code);

    let modules = compile_passes(&shader_code, passes.len())?;
    let ubo_node_id = create_ubo_node(&modules[0], &mut uniforms, &mut rtgraph_builder);

    let output_node_id = create_pass_nodes(
        &passes,
        modules,
        &named_buffers,
        &imported_image_bind_groups,
        &bind_group_layouts,
        &ubo_node_id,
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
    passes: &[isf::Pass],
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> Vec<NamedBuffer> {
    let mut named_buffers: Vec<NamedBuffer> = Vec::new();
    for pass in passes {
        if let Some(target) = &pass.TARGET {
            let format = pass_output_format(pass);
            let persistent_resource_id = if pass.PERSISTENT == Some(true) {
                Some(rtgraph_builder.add_resource(ResourceDesc::PingPongTexture(
                    PingPongTextureDesc { format },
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
    code_builder.add_define("#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw) // HACK(Jules F) To make sure gl_FragCoord matches the OpenGL convention that ISF shaders will expect\n");
    code_builder.add_define("#define isf_FragNormCoord (gl_FragCoord.xy / RENDERSIZE)\n");

    // Built-in uniforms
    add_builtin_uniform(
        &mut code_builder,
        &mut uniforms,
        "vec2",
        "render_size",
        "RENDERSIZE",
        UniformSourceDesc::RenderSize,
    );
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

    // UBO bind group layout (must be last) // TODO i think it must be last? To match the fact that is has the last index in the shader code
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

fn create_ubo_node(
    module: &naga::Module,
    uniforms: &mut Vec<UniformDesc>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) -> RuntimeNodeId {
    let layout = ubo_layout(module);
    for i in 0..layout.offsets.len() {
        uniforms[i].offset = layout.offsets[i];
    }
    rtgraph_builder.add(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
        size: layout.size,
        uniforms: std::mem::take(uniforms),
    }))
}

#[allow(clippy::too_many_arguments)]
fn create_pass_nodes(
    passes: &[isf::Pass],
    modules: Vec<naga::Module>,
    named_buffers: &[NamedBuffer],
    imported_image_bind_groups: &[BindGroupDesc],
    bind_group_layouts: &[BindGroupLayoutDesc],
    ubo_node_id: &RuntimeNodeId,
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

    let mut output_node_id = placeholder_node_id.clone(); // Will be overwritten by the last pass
    for (pass, module) in passes.iter().zip(modules) {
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
        // - UBO (shared by all passes)
        bind_groups.push(BindGroupDesc::UniformBuffer {
            node_id: ubo_node_id.clone(),
        });

        // Determine output target and format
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

        // Create the shader node
        let node_id =
            rtgraph_builder.add(RuntimeNodeDesc::FullscreenShader(RtnFullscreenShaderDesc {
                pipeline: FullscreenPipelineDesc {
                    fragment_source: ShaderSource::Naga(Cow::Owned(module)), // TODO if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                    entry_point: Some("main"),
                    bind_group_layouts: bind_group_layouts.to_vec(),
                },
                bind_groups,
                output_target,
                output_format,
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
    code_builder.add_ubo_fields(&format!("{glsl_type} {glsl_name};\n"));
    code_builder.add_define(&format!("#define {isf_name} ubo.{glsl_name}\n"));
    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source,
    });
}

fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    path: std::path::PathBuf,
    bind_group_layouts: &mut Vec<BindGroupLayoutDesc>,
    imported_image_bind_groups: &mut Vec<BindGroupDesc>,
    rtgraph_builder: &mut RuntimeGraphDescBuilder,
) {
    let node_id = rtgraph_builder.add(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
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
    let variable_id = input.NAME.clone();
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
                .eval_uniform_in_glsl(format!("ubo.{}", input.NAME).as_str())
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
        let input_declarations = format!(
            r"
layout (set = {ubo_set_index}, binding = 0) uniform UniformBufferObject {{
    {ubo_fields}
}} ubo;
{defines}
"
        );
        let image_declarations = if self.image_count == 0 {
            String::new() // TODO(Error) make a clear error message if the code contains a call IMG_NORM_PIXEL but has no images defined (otherwise they will get a weird error that IMG_NORM_PIXEL is not defined and not realize that the real problem is that they have not defined an image
        } else {
            format!(
                r"
{texture_declarations}
{imported_image_declarations}
vec4 IMG_NORM_PIXEL(int name_idx, vec2 coord)
{{
    switch(name_idx){{ // TODO using a switch might not be ideal for performance
        {img_norm_pixel_switch_cases}
    }}
    return vec4(0.0);
}}

vec4 IMG_PIXEL(int name_idx, vec2 coord)
{{
    switch(name_idx){{ // TODO using a switch might not be ideal for performance
        {img_pixel_switch_cases}
    }}
    return vec4(0.0);
}}

vec2 IMG_SIZE(int name_idx)
{{
    switch(name_idx){{ // TODO using a switch might not be ideal for performance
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

// TODO remove (?)
#[derive(Debug)]
pub struct UboLayoutDesc {
    pub size: u32,
    pub offsets: Vec<u32>,
}

fn ubo_layout(module: &naga::Module) -> UboLayoutDesc {
    let mut offsets = vec![];
    let mut size: u32 = 0;

    for ty in module.types.iter() {
        if ty.1.name == Some("UniformBufferObject".to_owned()) // TODO shouldn't hardcode the name of the ubo
            && let naga::ir::TypeInner::Struct { members, span } = &ty.1.inner
        {
            size = *span;
            for member in members {
                offsets.push(member.offset);
            }
        }
    }

    UboLayoutDesc { size, offsets }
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
