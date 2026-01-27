use compiler::compile_isf::compile_isf;
use compiler::*;
use nodeslib::*;
use runtime::runtime::*;
use runtime::variables::blackboard::Blackboard;
use runtime::variables::variable::*;
use runtime::variables::*;
use runtime::wgpu_context::*;
use serde::Serialize;
use std::path::Path;
mod event;
use event::SendableEvent;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri::{
    Emitter, Listener, Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory,
};
mod error;
use error::*;
mod compiler;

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
    node_content: String,
    node_path: String,
) {
    match compile_isf(
        &app.path() // TODO in debug we should use the src-tauri path instead. Or maybe just pass the absolute node path to the frontend so it can pass it back to us
            .resolve(format!("res/Nodes/{node_path}"), BaseDirectory::Resource)
            .unwrap(),
        &node_content,
        |event: event::SetVariable| {
            event.send(app.clone());
        },
    ) {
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

fn create_global_coollab_variables(app: AppHandle) {
    // TODO time var should be of type Time
    app.emit(
        "set_variable",
        event::SetVariable {
            id: "/Coollab/time".to_owned(),
            variable: Variable {
                name: "Time".to_owned(),
                content: Box::new(Float {
                    data: FloatData(0.0),
                    metadata: FloatMetadata {
                        default: 0.0,
                        identity: None,
                        min: None,
                        max: None,
                        steps: None,
                    },
                }),
            },
        },
    )
    .unwrap();

    app.emit(
        "set_variable",
        event::SetVariable {
            id: "/Coollab/time_is_paused".to_owned(),
            variable: Variable {
                name: "Time is Paused".to_owned(),
                content: Box::new(Bool {
                    data: BoolData(0),
                    metadata: BoolMetadata {
                        default: false,
                        identity: None,
                    },
                }),
            },
        },
    )
    .unwrap();
}

fn get_node_path(path: &Path, nodes_root_path: &Path) -> Result<NodePath> {
    // let base_canon = fs::canonicalize(nodes_root_path)?;
    // let target_canon = fs::canonicalize(path)?;

    // println!("{base_canon:#?}");
    // println!("{target_canon:#?}");
    // println!("-----");

    // Get relative path
    let relative = path
        .strip_prefix(&nodes_root_path)
        .expect("target is not inside base");

    // Split into components
    let components: Vec<&str> = relative
        .components()
        .map(|c| c.as_os_str().to_str().unwrap())
        .collect();

    if components.len() != 3 {
        return Err("Wrong nb folders".into()); // TODO nicer error
    }

    Ok(NodePath {
        tab: components[0].into(),
        category: components[1].into(),
        node: components[2].into(), // TODO do we need to remove the extension?
    })
}

fn get_node_content(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

// TODO recompile when node content changes
// TODO recompile when the image used by an ISF import changes

fn start_hot_reloading_nodes(app: AppHandle) -> Result<()> {
    let nodes_path = if (cfg!(debug_assertions)) {
        Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("res/Nodes")
    } else {
        app.path().resolve("res/Nodes", BaseDirectory::Resource)?
    }; // TODO retry if we fail to start watching
    let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["isf"])?; // TODO retry if we fail to start watching
    // TODO in release no need to constantly watch the nodes in Resource folder as it won't change, just watch the one in user data
    tauri::async_runtime::spawn(async move {
        loop {
            watcher.poll().unwrap();
            {
                let node_lib = app.state::<Mutex<NodesLibrary>>();
                let mut node_lib = node_lib.lock().unwrap();
                let mut has_changed = false;
                watcher.for_each_event(|path: &Path, event: foldwatch::Event| {
                    has_changed = true;
                    match event {
                        foldwatch::Event::Added | foldwatch::Event::Changed => {
                            node_lib.add_or_replace_node(
                                &get_node_path(path, &nodes_path).unwrap(),
                                get_node_content(path).unwrap(),
                            );
                        }
                        foldwatch::Event::Removed => {
                            node_lib.remove_node(&get_node_path(path, &nodes_path).unwrap());
                        }
                    }
                });
                if has_changed {
                    app.emit(
                        "set_nodes_lib",
                        // TODO don't send the whole lib, just the nodes that changed
                        // TODO don't send the content of the nodes, just their ID and thumbnail and name
                        node_lib.clone(),
                    );
                }
            }
            tokio::time::sleep(Duration::from_millis(1)).await; // Sleep at the beginning because the first time we
        }
    });
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // Start loading nodes as soon as possible since it can take a little bit of time
            app.manage(Mutex::new(NodesLibrary::default()));
            start_hot_reloading_nodes(app.handle().clone());

            //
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

            app.manage(Mutex::new(AppState::default()));

            let app_handle2 = app.handle().clone();
            app.listen("set_variable", move |event| {
                // TODO also do a ReceivableEvent trait to simplify this
                let bob = serde_json::from_str::<event::SetVariable>(event.payload());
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
                create_global_coollab_variables(app_handle.clone()); // HACK Done after page is loaded to make sure the frontend receives the events and knows about these variables
                {
                    let nodes_lib = app_handle.state::<Mutex<NodesLibrary>>();
                    let mut nodes_lib = nodes_lib.lock().unwrap();
                    app_handle.emit("set_nodes_lib", nodes_lib.clone());
                }
                // TODO maybe for variables we can do the same as node lib, send all the vars that are already created, instead of waiting to create them. This will prevent bugs in the future

                let app_handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(16)).await; // TODO why don't we sleep at the end of the loop? Why is the first frame delayed by 16ms?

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
                            event::SetVariable {
                                id: "/Coollab/time".to_owned(),
                                variable: time_var, // TODO proper way of telling the frontend that a variable has been updated
                            }
                            .send(app_handle.clone())
                        }
                    }
                });
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![preview_rect_changed, select_node,])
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
