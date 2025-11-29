// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use runtime::WgpuContext;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Listener, Manager, RunEvent, WindowEvent, async_runtime::block_on};
use variables::{ColorGradient, VariablesStore};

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

struct AppState {
    playing: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self { playing: false }
    }
}

fn main() {
    let mut bob = 0;
    tauri::Builder::default()
        .setup(move |app| {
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
        .invoke_handler(tauri::generate_handler![set_variable])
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
