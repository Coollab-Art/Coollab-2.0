use runtime::WgpuContext;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{
    Listener, Manager, RunEvent, WindowEvent, async_runtime::block_on, path::BaseDirectory,
};
use variables::{ColorGradient, VariablesStore};

use notify::{Event, RecursiveMode, Result, Watcher};
use std::fs;
use std::path::Path;
use std::sync::mpsc;

use nodeslib::*;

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
fn get_nodes_lib() -> Library {
    let path = Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes");

    let mut library = Library::new();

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
                );
                category.add_node(node);
            }
            tab.add_category(category);
        }
        library.add_tab(tab);
    }

    library
}

struct AppState {
    playing: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self { playing: false }
    }
}

pub fn run() {
    let mut bob = 0;
    tauri::Builder::default()
        .setup(move |app| {
            let resource_path = app.path().resolve("res/Nodes", BaseDirectory::Resource)?;

            let mut store = VariablesStore::default();
            store.set("test_color_gradient".to_owned(), ColorGradient::default());
            app.manage(Mutex::new(store));

            {
                let window = app.get_webview_window("main").unwrap();
                let size = window.inner_size().unwrap();
                let ctx = block_on(WgpuContext::new(window, size.width, size.height));
                // ctx.update_gradient_texture(&ColorGradient::default());
                app.manage(Mutex::new(ctx));
            }

            app.manage(Mutex::new(AppState::default()));

            let app_handle2 = app.handle().clone();
            app.listen("set_playing", move |event| {
                if let Ok(payload) = serde_json::from_str::<bool>(event.payload()) {
                    let guard = app_handle2.state::<Mutex<AppState>>();
                    let mut state = guard.lock().unwrap();
                    state.playing = payload;
                }
            });

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                // A loop that takes output from the async process and sends it
                // to the webview via a Tauri Event
                loop {
                    tokio::time::sleep(Duration::from_millis(1)).await;

                    let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                    let wgpu_context = wgpu_context.lock().unwrap();

                    let play = app_handle
                        .state::<Mutex<AppState>>()
                        .lock()
                        .unwrap()
                        .playing;
                    if play {
                        bob += 34987561;
                        bob %= 100;
                    }
                    // let mut rng = rand::rng();
                    // if rng.random_bool(1.0 / 100.0) {
                    //     // app_handle.emit("set_playing", !play).unwrap();
                    // }

                    wgpu_context.draw(bob);
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![set_variable, get_nodes_lib])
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
