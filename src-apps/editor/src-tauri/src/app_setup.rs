use crate::event::EmitableEvent;
use crate::event::{self, ListenableEvent};
use crate::github_isf::OnlineShaderIndex;
use crate::prelude::*;
use compiler::nodeslib::{NodePath, NodesLibrary};
use runtime::*;
use std::fs::File;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use tauri::path::BaseDirectory;
use tauri::{Manager, async_runtime::block_on};
use tracing::Level;
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::fmt::writer::MakeWriterExt;
use utils::foldwatch;
pub fn app_setup(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let log_file = std::sync::Mutex::new(
        File::create(app.path().resolve("app.log", BaseDirectory::AppData)?).unwrap(), // TODO this will fail if the AppData dir (com.coollab.editor) does not exist yet. We should make sure to create it first
    );
    tracing_subscriber::fmt()
        .log_internal_errors(false)
        .with_ansi(false)
        .with_file(true)
        .with_level(true)
        .with_line_number(true)
        .with_span_events(FmtSpan::ENTER | FmtSpan::EXIT)
        .with_target(true)
        .with_thread_ids(true)
        .with_thread_names(true)
        .pretty()
        .with_max_level(tracing::Level::WARN)
        .with_writer(log_file.and(std::io::stderr))
        .init();

    event::LogMessage::listen(app.handle().clone(), |e: event::LogMessage| {
        println!("{:#?}", e);
    });
    tracing::event!(Level::INFO, "something has happened!");

    // Clean up old cached online shaders
    crate::command::select_online_node::cleanup_old_online_shader_cache();
    // Start loading nodes as soon as possible since it can take a little bit of time
    app.manage(Mutex::new(NodesLibrary::default()));
    start_hot_reloading_nodes(app.handle().clone()).unwrap();

    // Runtime
    {
        let window = app.get_webview_window("main").unwrap();
        let window_size = window.inner_size().unwrap();
        app.manage::<Mutex<Runtime>>(Mutex::new(Runtime::new(
            window.clone(),
            utils::ImageSize {
                width: window_size.width,
                height: window_size.height,
            },
        )));
    }
    app.manage::<Mutex<Option<PreviewRect>>>(Mutex::new(None));
    app.manage::<Mutex<Option<OnlineShaderIndex>>>(Mutex::new(None));

    // Blackboard
    {
        let app_handle = app.handle().clone();
        event::SetVariable::listen(app_handle.clone(), move |event: event::SetVariable| {
            let runtime = app_handle.state::<Mutex<Runtime>>();
            let mut runtime = runtime.lock().unwrap();
            runtime.blackboard_mut().set(event.id, event.variable);
        });
    }
    create_global_coollab_variables(app.handle().clone()); // Instead of calling many setvar event, init the blackboard with the variables

    Ok(())
}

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
            version: 0, // TODO shouldn't need to specify it manually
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
            version: 0,
        },
    }
    .emit(app.clone());

    event::SetVariable {
        id: "/Coollab/date".to_owned(),
        variable: Variable {
            name: "Date".to_owned(),
            content: Box::new(Vec4 {
                data: Vec4Data::new(0.0, 0.0, 0.0, 0.0),
                metadata: Vec4Metadata::default(),
            }),
            version: 0,
        },
    }
    .emit(app.clone());
}

// TODO recompile when node content changes
// TODO recompile when the image used by an ISF import changes
fn start_hot_reloading_nodes(app: tauri::AppHandle) -> Result<()> {
    let nodes_path = if cfg!(debug_assertions) {
        Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("res/Nodes")
    } else {
        app.path().resolve("res/Nodes", BaseDirectory::Resource)?
    }; // TODO retry if we fail to start watching
    let mut watcher = foldwatch::Watcher::new([nodes_path.clone()], ["fs"])?; // TODO retry if we fail to start watching // TODO should also watch for the .vs files, but not add them to list of nodes since they always already accompany a .fs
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

fn get_node_content(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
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
