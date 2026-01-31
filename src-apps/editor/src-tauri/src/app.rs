#![allow(clippy::single_match)]
use crate::compiler::compile_isf::compile_isf;
use crate::compiler::nodeslib::*;
use crate::error::*;
use crate::event::{self, EmitableEvent, ListenableEvent};
use runtime::variables::blackboard::Blackboard;
use runtime::variables::variable::*;
use runtime::variables::*;
use runtime::wgpu_context::*;
use runtime::{runtime::*, wgpu_context};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri::{
    Emitter, Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory,
};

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

#[tauri::command]
fn preview_rect_changed(
    preview_rect: tauri::State<'_, Mutex<Option<PreviewRect>>>,
    window: tauri::Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let scale_factor = window.scale_factor().unwrap_or(1.0) as f32;
    let mut preview_rect = preview_rect.lock().unwrap();
    *preview_rect = Some(PreviewRect {
        x: x * scale_factor,
        y: y * scale_factor,
        w: w * scale_factor,
        h: h * scale_factor,
    });
}

#[tauri::command]
fn select_node(app: tauri::AppHandle, node_content: String, node_path: String) {
    match compile_isf(
        &app.path() // TODO in debug we should use the src-tauri path instead. Or maybe just pass the absolute node path to the frontend so it can pass it back to us
            .resolve(format!("res/Nodes/{node_path}"), BaseDirectory::Resource)
            .unwrap(),
        &node_content,
        |event: event::SetVariable| {
            event.emit(app.clone());
        },
    ) {
        Ok(runtime_graph) => {
            let wgpu_ctx = app.state::<Mutex<WgpuContext>>();
            let wgpu_ctx = wgpu_ctx.lock().unwrap();

            let output = app.state::<Mutex<Output>>();
            let output = output.lock().unwrap();

            let scene_instance = app.state::<Mutex<Option<SceneInstance>>>();
            let mut scene_instance = scene_instance.lock().unwrap();

            *scene_instance = SceneInstance::new(
                // TODO check if still true // NB: very important to create the pipelines after creating all the variables, because the buffers will be filled with the current values of all the variables so they need to exist. (And also after we lock the blackboard we can't emit events that set  variables, as they would need to lock the blackboard too)
                &wgpu_ctx,
                &runtime_graph,
                output.swapchain_format,
            );
        }
        Err(error) => {
            event::LogMessage {
                title: "ISF Error".into(),
                content: error.to_string(),
            }
            .emit(app.clone()); // TODO if we fail to send a message to the frontend, store it somewhere and retry later (maybe do something where we store all events sent before "frontend_ready", and resend them when done? That seems dodgy though

            let scene_instance = app.state::<Mutex<Option<SceneInstance>>>();
            let mut scene_instance = scene_instance.lock().unwrap();
            *scene_instance = None;
        }
    }
}

#[tauri::command]
fn export_image(app: tauri::AppHandle, width: u32, height: u32, path: PathBuf) {
    let ctx = app.state::<Mutex<WgpuContext>>();
    let ctx = ctx.lock().unwrap();

    let blackboard = app.state::<Mutex<Blackboard>>();
    let blackboard = blackboard.lock().unwrap();

    let scene_instance = app.state::<Mutex<Option<SceneInstance>>>();
    let mut scene_instance = scene_instance.lock().unwrap();

    if scene_instance.is_none() {
        return; // TODO use ? to auto return, and have the Option log an error message
    }

    let mut exporter = runtime::image_exporter::ImageExporter::default(); // TODO keep the exporter alive to avoid recreating the gpu resources? But they might need to be recreated anyways

    exporter.export(
        &ctx,
        runtime::image_exporter::ImageFormat {
            extension: runtime::image_exporter::ImageExtension::PNG,
            width,
            height,
        },
        |texture, encoder| {
            scene_instance
                .as_mut()
                .unwrap()
                .render(texture, encoder, &ctx, &blackboard);
        },
        &path,
    );
}

#[tauri::command]
fn export_all_nodes_thumbnails(app: tauri::AppHandle) {
    let node_lib = app.state::<Mutex<NodesLibrary>>();
    let node_lib = node_lib.lock().unwrap();

    for tab in &node_lib.tabs {
        // TODO tabs categories and nodes should not be public, we should just have an iterator over all the nodes
        for cat in &tab.categories {
            for node in &cat.nodes {
                select_node(app.clone(), node.content.clone(), "2D\\Test ISF".into()); // TODO just create a scene here, and give it the right texture format, not the one of the swapchain
                export_image(
                    app.clone(),
                    150,
                    150,
                    format!("C:/Users/fouch/Downloads/{}.png", node.name).into(),
                );
            }
        }
    }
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

#[tauri::command]
fn on_frontend_ready(
    app: tauri::AppHandle,
    blackboard: tauri::State<'_, Mutex<Blackboard>>,
    nodes_lib: tauri::State<'_, Mutex<NodesLibrary>>,
    window: tauri::Window,
) {
    window.show().unwrap(); // The window is hidden at the beginning and only shown when frontend is ready, to avoid having a fully transparent window which is confusing
    {
        let nodes_lib = nodes_lib.lock().unwrap();
        app.emit("set_nodes_lib", &*nodes_lib).unwrap();
    }
    {
        let blackboard = blackboard.lock().unwrap();
        app.emit("init_blackboard", &*blackboard).unwrap();
    }

    {
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(16)).await; // TODO why don't we sleep at the end of the loop? Why is the first frame delayed by 16ms?

                let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                let wgpu_context = wgpu_context.lock().unwrap(); // TODO lock both wgpu_context and runtime at the same time to avoid deadlock

                let scene_instance = app_handle.state::<Mutex<Option<SceneInstance>>>();
                let mut scene_instance = scene_instance.lock().unwrap();
                let preview_rect = app_handle.state::<Mutex<Option<PreviewRect>>>();
                let preview_rect = preview_rect.lock().unwrap();
                if let Some(scene_instance) = &mut *scene_instance
                    && let Some(preview_rect) = &*preview_rect
                {
                    let output = app_handle.state::<Mutex<Output>>();
                    let mut output = output.lock().unwrap();
                    let blackboard = app_handle.state::<Mutex<Blackboard>>();
                    let mut blackboard = blackboard.lock().unwrap();

                    output.render(&wgpu_context, &blackboard, &preview_rect, scene_instance);
                    scene_instance.update(&mut blackboard); // Must update after rendering, because on the first frame time, delta time and frame index should be 0
                    let time_var = blackboard.get("/Coollab/time").unwrap().clone();
                    drop(blackboard); // To avoid deadlock when emitting the set_variable event 
                    event::SetVariable {
                        id: "/Coollab/time".to_owned(),
                        variable: time_var, // TODO proper way of telling the frontend that a variable has been updated
                    }
                    .emit(app_handle.clone())
                }
            }
        });
    }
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
            preview_rect_changed,
            select_node,
            on_frontend_ready,
            export_image,
            export_all_nodes_thumbnails,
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
