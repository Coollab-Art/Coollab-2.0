use super::isf;
use crate::error::*;
use naga::front::glsl;
use runtime::runtime_desc::*;
use runtime::variables::*;
use std::path::Path;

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

pub fn compile_isf<'a>(
    path_to_folder_containing_node: &'a Path,
    node_content: &'a str,
    set_variable: impl Fn(/*variable_id: */ String, Variable),
) -> Result<RuntimeGraphDesc<'a>> {
    // let bob = parse_code_blocks(&node_content).unwrap();
    // let wgsl_code = bob.iter().find(|e| e.language == "wgsl").unwrap();
    // let mut rt = rt.lock().unwrap();
    // let wgpu_ctx = wgpu_ctx.lock().unwrap();
    // *rt = Runtime::new(
    //     &wgpu_ctx,
    //     &RuntimeGraph {
    //         fullscreen_pipeline: runtime_graph::FullscreenPipeline {
    //             fragment_source: runtime_graph::ShaderSource::Wgsl(Cow::Borrowed(&wgsl_code.code)),
    //         },
    //     },
    // )
    let isf = isf::parse_isf(&node_content)?;
    let mut ubo_fields = String::new();
    let mut defines = String::new();
    let mut uniforms = Vec::<UniformDesc>::new();

    let mut add_uniform = |source: UniformSourceDesc| {
        uniforms.push(UniformDesc {
            offset: 0, // Will be set later once we have the full shader code
            source,
        });
    };

    //     rename runtime-graph as runtimeDesc?
    // the runtime desc could store a naga::Ir to make it faster to load in the runtime than a wgsl code that we would need to re-parse. But also if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
    let mut imported_image_declarations = String::new();
    let mut textures_declarations = String::new();
    let mut img_norm_pixel_switch_cases = String::new();
    let mut img_pixel_switch_cases = String::new();
    let mut img_size_switch_cases = String::new();
    let mut next_bind_group_idx = 1;
    let mut image_count = 0;
    let mut image_bind_groups = Vec::<BindGroupDesc>::new();

    let mut add_image = |name, path| {
        // TODO display error to isf dev if "path" is an absolute path
        let abs_path = path_to_folder_containing_node
            .join(path)
            .canonicalize()
            .unwrap(); // Will return an error if the file does not exist
        image_bind_groups.push(BindGroupDesc {
            index: next_bind_group_idx,
            content: BindGroupContentDesc::Texture2D {
                source: Texture2DSourceDesc::ImportFile { path: abs_path },
            },
        });
        imported_image_declarations += &format!("const int {name} = {image_count};\n");
        textures_declarations += &format!(
            r"
layout(set = {next_bind_group_idx}, binding = 0) uniform texture2D {name}CoollabTexture;
layout(set = {next_bind_group_idx}, binding = 1) uniform sampler {name}CoollabSampler;
layout(set = {next_bind_group_idx}, binding = 2) uniform vec2 {name}CoollabSize;
"
        );
        img_norm_pixel_switch_cases += &format!(
            r"
case {name}:
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), coord);
    "
        );
        img_pixel_switch_cases += &format!(
            r"
case {name}:
    return texture(sampler2D({name}CoollabTexture, {name}CoollabSampler), coord / {name}CoollabSize);
    "
        );
        img_size_switch_cases += &format!(
            r"
case {name}:
    return {name}CoollabSize;
    "
        );
        image_count += 1;
        next_bind_group_idx += 1;
    };

    defines += "#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw) // HACK(Jules F) To make sure gl_FragCoord matches the OpenGL convention that ISF shaders will expect\n";
    defines += "#define isf_FragNormCoord (gl_FragCoord.xy / RENDERSIZE)\n";

    ubo_fields += "float delta_time;\n";
    defines += "#define TIMEDELTA ubo.delta_time\n";
    add_uniform(UniformSourceDesc::RuntimeInternalVariable {
        id: "delta_time".to_owned(),
    });

    ubo_fields += "int frame_index;\n";
    defines += "#define FRAMEINDEX ubo.frame_index\n";
    add_uniform(UniformSourceDesc::SceneInternalVariable {
        id: "frame_index".to_owned(),
    });

    ubo_fields += "vec2 render_size;\n";
    defines += "#define RENDERSIZE ubo.render_size\n";
    add_uniform(UniformSourceDesc::RenderSize);

    ubo_fields += "float time;\n";
    defines += "#define TIME ubo.time\n";
    add_uniform(UniformSourceDesc::BlackboardVariable {
        id: "/Coollab/time".to_owned(),
    });

    for input in isf.meta.INPUTS.iter() {
        match input.metadata {
            super::isf::Metadata::Image {} => {
                add_image(&input.NAME, "../testpattern-1.png");
            }
            _ => {
                let variable_id = input.NAME.clone();
                let variable = Variable {
                    name: input.LABEL.as_ref().unwrap_or(&input.NAME).clone(),
                    content: conv(&input.metadata),
                };

                ubo_fields += format!(
                    "{} {};\n",
                    variable.content.glsl_type_as_string(),
                    input.NAME
                )
                .as_str();

                // TODO for bool instead of just return ubo.field we need to compare != 0
                defines += format!(
                    "#define {} ({})\n", // We can't  declare a variable in global scope since it depends on a uniform, so instead we use a define
                    input.NAME,
                    variable
                        .content
                        .eval_uniform_in_glsl(format!("ubo.{}", input.NAME).as_str())
                )
                .as_str();

                add_uniform(UniformSourceDesc::BlackboardVariable {
                    id: variable_id.clone(),
                });

                set_variable(variable_id, variable);
            }
        }
    }

    if let Some(imported) = &isf.meta.IMPORTED {
        for kv in imported {
            add_image(kv.0, &kv.1.PATH);
        }
    }
    let input_declarations = format!(
        r"
layout (set = 0, binding = 0) uniform UniformBufferObject {{
    {ubo_fields}
}} ubo;
{defines}
"
    );
    let image_declarations = if image_count == 0 {
        String::new() // TODO(Error) make a clear error message if the code contains a call IMG_NORM_PIXEL but has no images defined (otherwise they will get a weird error that IMG_NORM_PIXEL is not defined and not realize that the real problem is that they have not defined an image
    } else {
        format!(
            r"
{textures_declarations}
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
    let shader_code = format!(
        r"out vec4 gl_FragColor;
{input_declarations}
{image_declarations}

{}",
        isf.code
    );

    let module = glsl::Frontend::default() // TODO reuse the Frontend to improve performance
        .parse(
            &glsl::Options {
                stage: naga::ShaderStage::Fragment,
                defines: Default::default(),
            },
            &shader_code,
        )
        .map_err(|e| {
            format!(
                "{} while compiling shader:\n\n{shader_code}",
                e.emit_to_string(&shader_code)
            )
        })?;

    let layout = ubo_layout(&module);
    for i in 0..layout.offsets.len() {
        uniforms[i].offset = layout.offsets[i];
    }

    let mut bind_groups = vec![BindGroupDesc {
        index: 0,
        content: BindGroupContentDesc::UniformBuffer {
            size: layout.size,
            uniforms,
        },
    }];
    bind_groups.append(&mut image_bind_groups);
    Ok(RuntimeGraphDesc {
        fullscreen_pipeline: FullscreenPipelineDesc {
            // TODO the ShaderSource can be a NagaIR, we don't need to regenerate some wgsl after modifying the AST, we can keep the NAGA IR
            // And does it prevent the crash if shader validation fails? Maybe we can validate the AST properly, and only try to compile the shader if it's ok
            fragment_source: ShaderSource::Naga(std::borrow::Cow::Owned(module)),
            entry_point: Some("main"),
            bind_groups,
        },
    })
}

fn ubo_layout(module: &naga::Module) -> UboLayoutDesc {
    let mut offsets = vec![];
    let mut size: u32 = 0;

    for ty in module.types.iter() {
        if ty.1.name == Some("UniformBufferObject".to_owned())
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
