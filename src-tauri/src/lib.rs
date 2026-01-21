#![allow(warnings)] // TODO remove
use isf::parse_isf;
use nodeslib::*;
use parsing::*;
use rand::Rng;
use runtime::*;
use runtime_graph::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;
use tauri::AppHandle;
use tauri::{
    Emitter, Listener, Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory,
};
use variables::*;

// #[tauri::command]
// fn set_variable(
//     var_store: tauri::State<'_, Mutex<VariablesStore>>,
//     wgpu_ctx: tauri::State<'_, Mutex<WgpuContext>>,
//     name: String,
//     value: ColorGradient,
// ) {
//     let mut var_store = var_store.lock().unwrap();
//     var_store.set(name, value);
//     let mut wgpu_ctx = wgpu_ctx.lock().unwrap();
//     wgpu_ctx.update_gradient_texture(var_store.get("test_color_gradient").unwrap());
// }

#[tauri::command]
fn preview_rect_changed(
    preview_rect: tauri::State<'_, Mutex<PreviewRect>>,
    window: tauri::Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let scale_factor = window.scale_factor().unwrap_or(1.0) as f32;
    let mut preview_rect = preview_rect.lock().unwrap();
    *preview_rect = PreviewRect {
        x: x * scale_factor,
        y: y * scale_factor,
        w: w * scale_factor,
        h: h * scale_factor,
    };
}

#[tauri::command]
fn get_nodes_lib() -> NodeLibrary {
    create_node_lib(Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes"))
}

#[tauri::command]
fn get_legacy_nodes_lib() -> NodeLibrary {
    create_node_lib(Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes Legacy"))
}

fn conv(meta: &isf::Metadata) -> Box<dyn VariableContent> {
    match meta {
        isf::Metadata::Float {
            DEFAULT,
            IDENTITY: _,
            MIN,
            MAX,
        } => {
            let metadata = FloatMetadata {
                default: DEFAULT.unwrap_or(0.0),
                min: MIN.unwrap_or(0.0),
                max: MAX.unwrap_or(1.0),
                ..Default::default()
            };
            Box::new(Float {
                data: FloatData(metadata.default),
                metadata,
            })
        }
        isf::Metadata::Bool {
            DEFAULT,
            IDENTITY: _,
        } => {
            let metadata = BoolMetadata {
                default: DEFAULT.unwrap_or(false),
            };
            Box::new(Bool {
                data: BoolData(if metadata.default { 1 } else { 0 }),
                metadata,
            })
        }
        isf::Metadata::Event {} => {
            // TODO maybe we want a separate Event variable, with a button as UI. But for now we just interpret it as a bool
            let metadata = BoolMetadata { default: false };
            Box::new(Bool {
                data: BoolData(0),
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
            let default_meta = EnumMetadata::default();
            let metadata = EnumMetadata {
                default: DEFAULT.unwrap_or(default_meta.default),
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
            let default_meta = ColorMetadata::default();
            let metadata = ColorMetadata {
                default: DEFAULT
                    .map(|arr| ColorData {
                        r: arr[0],
                        g: arr[1],
                        b: arr[2],
                        a: arr[3],
                    })
                    .unwrap_or(default_meta.default),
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
            let default_meta = Vec2Metadata::default();
            let metadata = Vec2Metadata {
                default: DEFAULT
                    .map(|arr| glam::Vec2::new(arr[0], arr[1]))
                    .unwrap_or(default_meta.default),
                identity: IDENTITY.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                min: MIN.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                max: MAX.map(|arr| glam::Vec2::new(arr[0], arr[1])),
            };
            Box::new(Vec2 {
                data: Vec2Data(metadata.default),
                metadata,
            })
        }
        _ => unimplemented!(),
    }
}

fn compile_isf(node_content: &str, app: AppHandle) -> isf::Result<RuntimeGraph> {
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
    let isf = parse_isf(&node_content)?;
    let mut ubo_fields = String::new();
    let mut defines = String::new();
    let mut uniforms = Vec::<Uniform>::new();

    let mut add_uniform = |source: UniformSource| {
        uniforms.push(Uniform {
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
    let mut image_bind_groups = Vec::<BindGroup>::new();

    let mut add_image = |name, path| {
        let root_path = Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes/2D/Test ISF");
        // TODO display error to isf dev if "path" is an absolute path
        let abs_path = root_path.join(path).canonicalize().unwrap(); // Will return an error if the file does not exist
        image_bind_groups.push(BindGroup {
            index: next_bind_group_idx,
            content: BindGroupContent::Texture2D {
                source: Texture2DSource::ImportFile { path: abs_path },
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
    add_uniform(UniformSource::InternalVariable {
        id: "delta_time".to_owned(),
    });

    ubo_fields += "int frame_index;\n";
    defines += "#define FRAMEINDEX ubo.frame_index\n";
    add_uniform(UniformSource::InternalVariable {
        id: "frame_index".to_owned(),
    });

    ubo_fields += "vec2 render_size;\n";
    defines += "#define RENDERSIZE ubo.render_size\n";
    add_uniform(UniformSource::RenderSize);

    ubo_fields += "float time;\n";
    defines += "#define TIME ubo.time\n";
    add_uniform(UniformSource::BlackboardVariable {
        id: "/Coollab/time".to_owned(),
    });

    for input in isf.meta.INPUTS.iter() {
        match input.metadata {
            isf::Metadata::Image {} => {
                add_image(&input.NAME, "../testpattern-1.png");
            }
            _ => {
                let event = Event_SetVariable {
                    id: input.NAME.clone(),
                    variable: Variable {
                        name: input.LABEL.as_ref().unwrap_or(&input.NAME).clone(),
                        content: conv(&input.metadata),
                    },
                };

                ubo_fields += format!(
                    "{} {};\n",
                    event.variable.content.glsl_type_as_string(),
                    input.NAME
                )
                .as_str();

                // TODO for bool instead of just return ubo.field we need to compare != 0
                defines += format!(
                    "#define {} ({})\n", // We can't  declare a variable in global scope since it depends on a uniform, so instead we use a define
                    input.NAME,
                    event
                        .variable
                        .content
                        .eval_uniform_in_glsl(format!("ubo.{}", input.NAME).as_str())
                )
                .as_str();

                add_uniform(UniformSource::BlackboardVariable {
                    id: event.id.clone(),
                });

                app.emit("set_variable", event).unwrap();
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
        r"
out vec4 gl_FragColor;
{input_declarations}
{image_declarations}

{}",
        isf.code
    );
    println!("{}", shader_code);

    let layout = compiler::ubo_layout(&shader_code);
    for i in 0..layout.offsets.len() {
        uniforms[i].offset = layout.offsets[i];
    }

    let mut bind_groups = vec![BindGroup {
        index: 0,
        content: BindGroupContent::UniformBuffer {
            size: layout.size,
            uniforms,
        },
    }];
    bind_groups.append(&mut image_bind_groups);
    Ok(RuntimeGraph {
        fullscreen_pipeline: runtime_graph::FullscreenPipeline {
            // TODO the ShaderSource can be a NagaIR, we don't need to regenerate some wgsl after modifying the AST, we can keep the NAGA IR
            // And does it prevent the crash if shader validation fails? Maybe we can validate the AST properly, and only try to compile the shader if it's ok
            fragment_source: runtime_graph::ShaderSource::Glsl {
                shader: shader_code.clone().into(),
                stage: naga::ShaderStage::Fragment,
                defines: &[],
            },
            entry_point: Some("main"),
            bind_groups,
        },
    })
}

#[derive(Serialize, Debug, Clone)]
struct Event_LogMessage {
    title: String,
    content: String,
}

#[tauri::command]
fn select_node(
    app: tauri::AppHandle,
    wgpu_ctx: tauri::State<'_, Mutex<WgpuContext>>,
    rt: tauri::State<'_, Mutex<Option<Runtime>>>,
    blackboard: tauri::State<'_, Mutex<Blackboard>>,
    node_content: String,
) {
    match (compile_isf(&node_content, app.clone())) {
        Ok(runtime_graph) => {
            let mut rt = rt.lock().unwrap();
            let wgpu_ctx = wgpu_ctx.lock().unwrap();
            *rt = Runtime::new(
                // TODO check if still true // NB: very important to create the pipelines after creating all the variables, because the buffers will be filled with the current values of all the variables so they need to exist. (And also after we lock the blackboard we can't emit events that set  variables, as they would need to lock the blackboard too)
                &wgpu_ctx,
                &runtime_graph,
            )
        }
        Err(error) => {
            app.emit(
                "log_message",
                Event_LogMessage {
                    title: "ISF Error".into(),
                    content: error.to_string(),
                },
            )
            .unwrap(); // TODO if we fail to send a message to the frontend, store it somewhere and retry later
            let mut rt = rt.lock().unwrap();
            *rt = None;
        }
    }
}

struct AppState {
    playing: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self { playing: false }
    }
}

pub fn create_node_lib(path: &Path) -> NodeLibrary {
    let mut library = NodeLibrary::new();

    for tab_entry in fs::read_dir(&path).unwrap() {
        let tab_entry = tab_entry.unwrap();
        if !tab_entry.path().is_dir() {
            continue;
        }
        let mut tab = Tab::new(tab_entry.file_name().into_string().unwrap());

        for category_entry in fs::read_dir(&tab_entry.path()).unwrap() {
            let category_entry = category_entry.unwrap();
            if !category_entry.path().is_dir() {
                continue;
            }
            let mut category = Category::new(category_entry.file_name().into_string().unwrap());

            for node_entry in fs::read_dir(&category_entry.path()).unwrap() {
                let node_entry = node_entry.unwrap();
                if node_entry.path().extension().and_then(|e| e.to_str()) != Some("isf") {
                    continue;
                }
                let node = Node::new(
                    node_entry
                        .path()
                        .file_stem()
                        .unwrap()
                        .to_os_string()
                        .into_string()
                        .unwrap(),
                    std::fs::read_to_string(node_entry.path()).unwrap(),
                );
                category.add_node(node);
            }
            tab.add_category(category);
        }
        library.add_tab(tab);
    }

    library
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Event_SetVariable {
    id: String,
    variable: Variable,
}

fn create_global_coollab_variables(app: AppHandle) {
    // TODO time var should be of type Time
    app.emit(
        "set_variable",
        Event_SetVariable {
            id: "/Coollab/time".to_owned(),
            variable: Variable {
                name: "Time".to_owned(),
                content: Box::new(Float {
                    data: FloatData(0.0),
                    metadata: FloatMetadata {
                        default: 0.0,
                        min: 0.0,
                        max: 10.0,
                        steps: None,
                    },
                }),
            },
        },
    )
    .unwrap();
    // TODO delta_time should not be a variable, it should be computed by the runtime before each render (by simply taking the delta between the time it saw last time and the time it sees now)
    // blackboard.set(
    //     "/Coollab/delta_time".to_owned(),
    //     Variable {
    //         name: "Delta Time".to_owned(),
    //         content: Box::new(Float {
    //             data: FloatData(0.0),
    //             metadata: FloatMetadata {
    //                 default: 0.0,
    //                 min: 0.0,
    //                 max: 1.0,
    //                 steps: None,
    //             },
    //         }),
    //     },
    // );

    app.emit(
        "set_variable",
        Event_SetVariable {
            id: "/Coollab/time_is_paused".to_owned(),
            variable: Variable {
                name: "Time is Paused".to_owned(),
                content: Box::new(Bool {
                    data: BoolData(0),
                    metadata: BoolMetadata { default: false },
                }),
            },
        },
    )
    .unwrap();
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let resource_path = app.path().resolve("res/Nodes", BaseDirectory::Resource)?;

            let mut blackboard = Blackboard::new();
            app.manage(Mutex::new(blackboard));

            app.manage(Mutex::new(PreviewRect::default())); // TODO should maybe be optional, so we don't render until we know it's size
            app.manage::<Mutex<Option<Runtime>>>(Mutex::new(None));

            {
                let window = app.get_webview_window("main").unwrap();
                let size = window.inner_size().unwrap();
                let ctx = block_on(WgpuContext::new(window, size.width, size.height));
                // ctx.update_gradient_texture(&ColorGradient::default());
                app.manage(Mutex::new(ctx));
            }

            app.manage(create_node_lib(Path::new(
                "C:/Dev/Coollab-2.0/src-tauri/res/Nodes",
            )));

            app.manage(Mutex::new(AppState::default()));

            let app_handle2 = app.handle().clone();
            app.listen("set_variable", move |event| {
                let bob = serde_json::from_str::<Event_SetVariable>(event.payload());
                if let Ok(payload) = bob {
                    let blackboard = app_handle2.state::<Mutex<Blackboard>>();
                    let mut blackboard = blackboard.lock().unwrap();
                    blackboard.set(payload.id, payload.variable);
                } else {
                    println!("Failed to deserialize payload {}", bob.err().unwrap());
                }
            });

            let app_handle = app.handle().clone();
            app.listen("frontend_ready", move |event| {
                for window in app_handle.webview_windows().values() {
                    window.show(); // Windows are hidden at the beginning and only shown when frontend is ready, to avoid having a fully transparent window which is confusing
                }
                create_global_coollab_variables(app_handle.clone()); // Done after page is loaded to make sure the frontend receives the events and knows about these variables

                let app_handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(16)).await;

                        let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                        let wgpu_context = wgpu_context.lock().unwrap(); // TODO lock both wgpu_context and runtime at the same time to avoid deadlock

                        let runtime = app_handle.state::<Mutex<Option<Runtime>>>();
                        let mut runtime = runtime.lock().unwrap();
                        let blackboard = app_handle.state::<Mutex<Blackboard>>();
                        let mut blackboard = blackboard.lock().unwrap();
                        let preview_rect = app_handle.state::<Mutex<PreviewRect>>();
                        let preview_rect = preview_rect.lock().unwrap();
                        if let Some(runtime) = &mut *runtime {
                            runtime.draw(&wgpu_context, &blackboard, &preview_rect);
                            runtime.update(&mut blackboard); // Must update after rendering, because on the first frame time, delta time and frame index should be 0
                            let time_var = blackboard.get("/Coollab/time").unwrap().clone();
                            drop(blackboard); // To avoid deadlock when emitting the set_variable event 
                            app_handle.emit(
                                "set_variable",
                                Event_SetVariable {
                                    id: "/Coollab/time".to_owned(),
                                    variable: time_var, // TODO proper way of telling the frontend that a variable has been updated
                                },
                            );
                        }
                    }
                });
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_nodes_lib,
            get_legacy_nodes_lib,
            preview_rect_changed,
            select_node,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app_handle, event| match event {
            RunEvent::WindowEvent {
                label: _,
                event: WindowEvent::Resized(size),
                ..
            } => {
                let context = app_handle.state::<Mutex<WgpuContext>>();
                let mut context = context.lock().unwrap();
                context.resize(size.width, size.height);
            }
            _ => (),
        });
}
