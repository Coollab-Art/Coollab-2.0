#![allow(clippy::single_match)]
use crate::compiler::compile_isf::compile_isf;
use crate::compiler::nodeslib::*;
use crate::event::{self, EmitableEvent, ListenableEvent};
use crate::{command, error::*};
use runtime::runtime::*;
use runtime::variables::blackboard::Blackboard;
use runtime::variables::variable::*;
use runtime::variables::*;
use runtime::wgpu_context::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri::{Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory};

fn create_global_coollab_variables(app: tauri::AppHandle) {
    // TODO time var should be of type Time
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
    }
    .emit(app.clone());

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
    }
    .emit(app.clone());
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
    let nodes_path = if cfg!(debug_assertions) {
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
                    // TODO don't send the whole lib, just the nodes that changed
                    // TODO don't send the content of the nodes, just their ID and thumbnail and name
                    event::InitNodesLibrary(&*node_lib).emit(app.clone());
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
            start_hot_reloading_nodes(app.handle().clone()).unwrap();

            // Blackboard
            app.manage(Mutex::new(Blackboard::new()));
            {
                let app_handle = app.handle().clone();
                event::SetVariable::listen(app_handle.clone(), move |event: event::SetVariable| {
                    let blackboard = app_handle.state::<Mutex<Blackboard>>();
                    let mut blackboard = blackboard.lock().unwrap();
                    blackboard.set(event.id, event.variable);
                });
            }
            create_global_coollab_variables(app.handle().clone()); // Instead of calling many setvar event, init the blackboard with the variables

            // Other variables
            app.manage::<Mutex<Option<PreviewRect>>>(Mutex::new(None));
            app.manage::<Mutex<Option<SceneInstance>>>(Mutex::new(None));

            // Create wgpu context
            let window = app.get_webview_window("main").unwrap();
            let size = window.inner_size().unwrap();
            let wgpu_context = block_on(WgpuContext::new(window, size.width, size.height));
            app.manage::<Mutex<Output>>(Mutex::new(Output::new(&wgpu_context))); // TODO render a checkerboard background on the output immediately
            app.manage(Mutex::new(wgpu_context));

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            command::preview_rect_changed,
            command::select_node,
            command::on_frontend_ready,
            command::export_image,
            command::export_all_nodes_thumbnails,
        ])
        .build(tauri::generate_context!())
        .unwrap()
        .run(move |app_handle, event| match event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Resized(new_size),
                ..
            } => {
                if label == "main" {
                    let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                    let mut wgpu_context = wgpu_context.lock().unwrap();
                    wgpu_context.resize(new_size.width, new_size.height);
                }
            }
            _ => (),
        });
}
