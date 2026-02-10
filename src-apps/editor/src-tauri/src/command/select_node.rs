use crate::event;
use crate::event::EmitableEvent;
use compiler::compile_isf::compile_isf;
use runtime::runtime::{DummyScene, IsfScene, Runtime};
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
            let ctx = app.state::<Mutex<WgpuContext>>();
            let ctx = ctx.lock().unwrap();
            let runtime = app.state::<Mutex<Runtime>>();
            let mut runtime = runtime.lock().unwrap();

            runtime.set_main_scene(Box::new(IsfScene::new(&ctx, &runtime_graph).unwrap()));
        }
        Err(error) => {
            event::LogMessage {
                level: event::LogLevel::Error,
                short_message: format!("Invalid node \"{node_path}\""), // TODO node_path doesn't include the node name, but we want to see the name in the logs
                details: error.to_string(),
            }
            .emit(app.clone()); // TODO if we fail to send a message to the frontend, store it somewhere and retry later (maybe do something where we store all events sent before "frontend_ready", and resend them when done? That seems dodgy though

            let runtime = app.state::<Mutex<Runtime>>();
            let mut runtime = runtime.lock().unwrap();
            runtime.set_main_scene(Box::new(DummyScene::default()));
        }
    }
}
