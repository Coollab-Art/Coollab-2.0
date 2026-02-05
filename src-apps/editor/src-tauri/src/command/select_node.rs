use crate::event;
use crate::event::EmitableEvent;
use compiler::compile_isf::compile_isf;
use runtime::runtime::{Output, SceneInstance};
use runtime::wgpu_context::WgpuContext;
use std::sync::Mutex;
use tauri::{Manager, path::BaseDirectory};

#[tauri::command]
pub fn select_node(app: tauri::AppHandle, node_content: String, node_path: String) {
    match compile_isf(
        &app.path() // TODO in debug we should use the src-tauri path instead. Or maybe just pass the absolute node path to the frontend so it can pass it back to us
            .resolve(format!("res/Nodes/{node_path}"), BaseDirectory::Resource)
            .unwrap(),
        &node_content,
        |id, variable| {
            event::SetVariable { id, variable }.emit(app.clone());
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
                level: event::LogLevel::Error,
                short_message: format!("Invalid node \"{node_path}\""),
                details: error.to_string(),
            }
            .emit(app.clone()); // TODO if we fail to send a message to the frontend, store it somewhere and retry later (maybe do something where we store all events sent before "frontend_ready", and resend them when done? That seems dodgy though

            let scene_instance = app.state::<Mutex<Option<SceneInstance>>>();
            let mut scene_instance = scene_instance.lock().unwrap();
            *scene_instance = None;
        }
    }
}
