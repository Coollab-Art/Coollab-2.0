use super::isf;
use crate::error::*;
use crate::glsl_to_naga_module::glsl_to_naga_module;
use runtime_desc::prelude::*;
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
    let mut code_builder = ShaderCodeBuilder::default();

    // Desc
    let mut bind_groups = Vec::<BindGroupDesc>::new(); // TODO there should be one list of bind_groups per pass
    let mut bind_group_layouts = Vec::<BindGroupLayoutDesc>::new();
    let mut uniforms = Vec::<UniformDesc>::new();

    // add_uniform
    let mut add_uniform = |source: UniformSourceDesc| {
        uniforms.push(UniformDesc {
            offset: 0, // Will be set later once we have the full shader code
            source,
        });
    };

    // add_texture_2d
    let mut add_texture_2d =
        |code_builder: &mut ShaderCodeBuilder, name: &str, node_id: RuntimeNodeId| {
            let bind_group_idx = bind_groups.len();
            bind_groups.push(BindGroupDesc::Texture2d(Texture2dDesc {
                source: Texture2dSourceDesc::RuntimeNode { id: node_id },
            }));
            bind_group_layouts.push(BindGroupLayoutDesc::Texture2D);
            code_builder.add_texture_2d(name, bind_group_idx);
        };

    // add_imported_image
    let mut add_imported_image = |code_builder: &mut ShaderCodeBuilder, name: &str, path: &Path| {
        // TODO display error to isf dev if "path" is an absolute path
        let abs_path = path_to_folder_containing_node
            .join(path)
            .canonicalize()
            .unwrap(); // Will return an error if the file does not exist
        let node_id = rtgraph_builder.add(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
            path: abs_path,
            is_hot_reloaded: false, // TODO should be true? Or configurable? Or hot reloaded if in isf dev mode?
        }));
        add_texture_2d(code_builder, name, node_id);
    };

    // Defines
    code_builder.add_define("#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw) // HACK(Jules F) To make sure gl_FragCoord matches the OpenGL convention that ISF shaders will expect\n");
    code_builder.add_define("#define isf_FragNormCoord (gl_FragCoord.xy / RENDERSIZE)\n");

    code_builder.add_ubo_fields("vec2 render_size;\n");
    code_builder.add_define("#define RENDERSIZE ubo.render_size\n");
    add_uniform(UniformSourceDesc::RenderSize);

    code_builder.add_ubo_fields("float delta_time;\n");
    code_builder.add_define("#define TIMEDELTA ubo.delta_time\n");
    add_uniform(UniformSourceDesc::RuntimeInternalVariable {
        id: "delta_time".to_owned(),
    });

    code_builder.add_ubo_fields("int frame_index;\n");
    code_builder.add_define("#define FRAMEINDEX ubo.frame_index\n");
    add_uniform(UniformSourceDesc::RuntimeInternalVariable {
        id: "frame_index".to_owned(),
    });

    code_builder.add_ubo_fields("float time;\n");
    code_builder.add_define("#define TIME ubo.time\n");
    add_uniform(UniformSourceDesc::BlackboardVariable {
        id: "/Coollab/time".to_owned(),
    });

    for input in isf.meta.INPUTS.iter() {
        match input.metadata {
            super::isf::Metadata::Image {} => {
                add_imported_image(
                    // TODO should be adding a texture 2D from a RuntimeNode instead
                    &mut code_builder,
                    &input.NAME,
                    Path::new("../testpattern-1.png"),
                );
            }
            _ => {
                let variable_id = input.NAME.clone();
                let variable = Variable {
                    name: input.LABEL.as_ref().unwrap_or(&input.NAME).clone(),
                    content: conv(&input.metadata),
                    version: 0,
                };

                code_builder.add_ubo_fields(
                    format!(
                        "{type} {name};\n",
                        r#type = variable.content.glsl_type_as_string(),
                        name = input.NAME
                    )
                    .as_str(),
                );

                code_builder.add_define(
                    format!(
                        "#define {name} ({value})\n", // We can't  declare a variable in global scope since it depends on a uniform, so instead we use a define
                        name = input.NAME,
                        value = variable
                            .content
                            .eval_uniform_in_glsl(format!("ubo.{}", input.NAME).as_str())
                    )
                    .as_str(),
                );

                add_uniform(UniformSourceDesc::BlackboardVariable {
                    id: variable_id.clone(),
                });

                set_variable(variable_id, variable); // TODO instead of setting the variable immediately, maybe we should return a list of VariableDesc that will then be instantiated by the runtime. This allows Variables to move back to the Runtime, and VariableDesc will be in the RuntimeDesc
            }
        }
    }

    if let Some(imported) = &isf.meta.IMPORTED {
        for kv in imported {
            add_imported_image(&mut code_builder, kv.0, Path::new(&kv.1.PATH));
        }
    }

    // if let Some(passes) = &isf.meta.PASSES {
    //     for pass in passes {
    //         if let Some(target) = pass.TARGET {
    //             add_image(kv.0, &kv.1.PATH);
    //         }
    //     }
    // }

    let shader_code = code_builder.build(isf.code);
    println!("{shader_code}");
    let module = glsl_to_naga_module(&shader_code, naga::ShaderStage::Fragment)?;

    let layout = ubo_layout(&module);
    for i in 0..layout.offsets.len() {
        uniforms[i].offset = layout.offsets[i];
    }

    // TODO share uniform buffers between passes? For example most of them need Time, Render Size, etc.
    let uniform_buffer_node_id =
        rtgraph_builder.add(RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
            size: layout.size,
            uniforms,
        }));
    bind_groups.push(BindGroupDesc::UniformBuffer {
        node_id: uniform_buffer_node_id,
    });
    bind_group_layouts.push(BindGroupLayoutDesc::UniformBuffer);

    let output_node_id =
        rtgraph_builder.add(RuntimeNodeDesc::FullscreenShader(RtnFullscreenShaderDesc {
            pipeline: FullscreenPipelineDesc {
                fragment_source: ShaderSource::Naga(std::borrow::Cow::Owned(module)), // TODO if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
                entry_point: Some("main"),
                bind_group_layouts,
            },
            bind_groups,
        }));

    let graph = rtgraph_builder.build();

    Ok((graph, output_node_id))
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
    pub fn add_texture_2d(&mut self, name: &str, bind_group_idx: usize) {
        let image_count = &self.image_count;

        self.imported_image_declarations += &format!("const int {name} = {image_count};\n");
        self.texture_declarations += &format!(
            r"
layout(set = {bind_group_idx}, binding = 0) uniform texture2D {name}CoollabTexture;
layout(set = {bind_group_idx}, binding = 1) uniform sampler {name}CoollabSampler;
layout(set = {bind_group_idx}, binding = 2) uniform vec2 {name}CoollabSize;
"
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

    pub fn add_ubo_fields(&mut self, line: &str) {
        self.ubo_fields += line;
    }

    pub fn add_define(&mut self, line: &str) {
        self.defines += line;
    }

    pub fn build(self, isf_code: &str) -> String {
        let ubo_fields = self.ubo_fields;
        let defines = self.defines;
        let texture_declarations = self.texture_declarations;
        let imported_image_declarations = self.imported_image_declarations;
        let img_norm_pixel_switch_cases = self.img_norm_pixel_switch_cases;
        let img_pixel_switch_cases = self.img_pixel_switch_cases;
        let img_size_switch_cases = self.img_size_switch_cases;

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
