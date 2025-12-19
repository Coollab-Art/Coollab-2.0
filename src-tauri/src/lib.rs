#![allow(warnings)] // TODO remove
use isf::parse_isf;
use rand::Rng;
use runtime::*;
use runtime_graph::RuntimeGraph;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{
    Emitter, Listener, Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory,
};
use variables::{ColorGradient, VariablesStore};

use nodeslib::*;
use parsing::*;

#[tauri::command]
fn set_variable(
    var_store: tauri::State<'_, Mutex<VariablesStore>>,
    wgpu_ctx: tauri::State<'_, Mutex<WgpuContext>>,
    name: String,
    value: ColorGradient,
) {
    let mut var_store = var_store.lock().unwrap();
    var_store.set(name, value);
    let mut wgpu_ctx = wgpu_ctx.lock().unwrap();
    wgpu_ctx.update_gradient_texture(var_store.get("test_color_gradient").unwrap());
}

#[tauri::command]
fn get_nodes_lib() -> NodeLibrary {
    create_node_lib(Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes"))
}

#[tauri::command]
fn get_legacy_nodes_lib() -> NodeLibrary {
    create_node_lib(Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes Legacy"))
}

fn conv(meta: &isf::Metadata) -> Arc<dyn VariableContent> {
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
            Arc::new(Float {
                data: FloatData(metadata.default),
                metadata,
            })
        }
        isf::Metadata::Bool {
            DEFAULT,
            IDENTITY: _,
        } => {
            let metadata = BooleanMetadata {
                default: DEFAULT.unwrap_or(false),
            };
            Arc::new(Boolean {
                data: BooleanData(metadata.default),
                metadata,
            })
        }
        _ => unimplemented!(),
    }
}

#[tauri::command]
fn select_node(
    app: tauri::AppHandle,
    wgpu_ctx: tauri::State<'_, Mutex<WgpuContext>>,
    rt: tauri::State<'_, Mutex<Option<Runtime>>>,
    node_content: String,
) {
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
    let isf = parse_isf(&node_content).unwrap();
    for input in isf.meta.INPUTS.iter() {
        app.emit(
            "set_variable",
            Event_SetVariable {
                id: input.NAME.clone(),
                variable: Variable {
                    name: input.LABEL.as_ref().unwrap_or(&input.NAME).clone(),
                    content: conv(&input.metadata),
                },
            },
        )
        .unwrap();
    }
    let input_declarations = "const bool TestBoolNAME = true;";
    let mut rt = rt.lock().unwrap();
    let wgpu_ctx = wgpu_ctx.lock().unwrap();
    *rt = Runtime::new(
        &wgpu_ctx,
        &RuntimeGraph {
            fullscreen_pipeline: runtime_graph::FullscreenPipeline {
                // TODO the ShaderSource can be a NagaIR, we don't need to regenerate some wgsl after modifying the AST, we can keep the NAGA IR
                fragment_source: runtime_graph::ShaderSource::Glsl {
                    shader: format!(
                        r#"
out vec4 gl_FragColor;
{input_declarations}

{}"#,
                        isf.code
                    )
                    .into(),
                    stage: naga::ShaderStage::Fragment,
                    defines: &[],
                },
                entry_point: Some("main"),
            },
        },
    )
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
                if node_entry.path().extension().and_then(|e| e.to_str()) != Some("clbnode") {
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

#[typetag::serde(tag = "type")]
trait VariableContent: std::fmt::Debug {
    fn debug(&self) -> String;
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Boolean {
    data: BooleanData,
    metadata: BooleanMetadata,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct BooleanData(bool);
#[derive(Serialize, Deserialize, Clone, Debug)]
struct BooleanMetadata {
    default: bool,
}
#[typetag::serde]
impl VariableContent for Boolean {
    fn debug(&self) -> String {
        format!("Boolean: {}", self.data.0)
    }
}

// TODO create our own VARIABLE macro that does some of the boilerplate?
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Float {
    data: FloatData,
    metadata: FloatMetadata,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct FloatData(f32);
#[derive(Serialize, Deserialize, Clone, Debug)]
struct FloatMetadata {
    default: f32,
    min: f32,
    max: f32,
    steps: Option<f32>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd
                        // display_precision // to allow some vars to have very precise decimals
}
impl Default for FloatMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: 0.0,
            max: 1.0,
            steps: None,
        }
    }
}
#[typetag::serde]
impl VariableContent for Float {
    fn debug(&self) -> String {
        format!("Float: {}", self.data.0)
    }
}

// #[derive(serde::Deserialize, serde::Serialize, Clone, Debug)]
// struct Color {
//     sRGB: String, // TODO use a vec4 (and specify alpha space?)
// }
// #[typetag::serde]
// impl VariableContent for Color {
//     fn debug(&self) -> String {
//         format!("Color: sRGB({})", self.sRGB)
//     }
// }

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Variable {
    name: String,
    #[serde(flatten)]
    content: Arc<dyn VariableContent>, // content = data + metadata
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Event_SetVariable {
    id: String,
    variable: Variable,
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let resource_path = app.path().resolve("res/Nodes", BaseDirectory::Resource)?;

            let mut store = VariablesStore::default();
            store.set("test_color_gradient".to_owned(), ColorGradient::default());
            app.manage(Mutex::new(store));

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
                println!("{:?}", event.payload());
                let bob = serde_json::from_str::<Event_SetVariable>(event.payload());
                if let Ok(payload) = bob {
                    println!("{:?}", payload);
                } else {
                    println!("Failed to deserialize payload {}", bob.err().unwrap());
                }
            });

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(1)).await;

                    let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                    let wgpu_context = wgpu_context.lock().unwrap(); // TODO lock both wgpu_context and runtime at the same time to avoid deadlock

                    let rt = app_handle.state::<Mutex<Option<Runtime>>>();
                    let rt = rt.lock().unwrap();
                    if rt.is_some() {
                        rt.as_ref().unwrap().draw(&wgpu_context);
                    }
                    // let mut rng = rand::rng();
                    // if rng.random_bool(0.001) {
                    //     app_handle
                    //         .emit(
                    //             "set_variable",
                    //             SetVarEvent {
                    //                 variable_uuid: "48a200e2-4b75-4be3-b297-2c6e99d1b3a0"
                    //                     .to_owned(),
                    //                 variable_value: 33.,
                    //             },
                    //         )
                    //         .unwrap();
                    // }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            set_variable,
            get_nodes_lib,
            get_legacy_nodes_lib,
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
