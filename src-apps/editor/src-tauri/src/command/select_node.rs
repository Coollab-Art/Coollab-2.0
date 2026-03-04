use crate::event;
use crate::event::EmitableEvent;
use ::runtime::*;
use compiler::compile_isf::compile_isf;
use std::sync::Mutex;
use tauri::{Manager, path::BaseDirectory};

#[tauri::command]
pub fn select_node(
    app: tauri::AppHandle,
    node_content: String,
    node_path: String,
    node_name: String,
) {
    match compile_isf(
        &app.path() // TODO in debug we should use the src-tauri path instead. Or maybe just pass the absolute node path to the frontend so it can pass it back to us
            .resolve(format!("res/Nodes/{node_path}"), BaseDirectory::Resource)
            .unwrap(),
        &node_content,
        &node_name,
        |id, variable| {
            event::SetVariable { id, variable }.emit(app.clone());
        },
    ) {
        Ok((graph_desc, output_node_id)) => {
            let runtime = app.state::<Mutex<Runtime>>();
            let mut runtime = runtime.lock().unwrap();

            if let Err(e) = runtime.set_runtime_graph(&graph_desc, output_node_id) {
                event::LogMessage {
                    level: event::LogLevel::Error,
                    short_message: format!("Failed to set runtime graph: {e}"),
                    details: "".into(),
                }
                .emit(app.clone());
            }
        }
        Err(error) => {
            event::LogMessage {
                level: event::LogLevel::Error,
                short_message: format!("Invalid node \"{node_name}\""),
                details: error.to_string(),
            }
            .emit(app.clone()); // TODO if we fail to send a message to the frontend, store it somewhere and retry later (maybe do something where we store all events sent before "frontend_ready", and resend them when done? That seems dodgy though

            // TODO
            // let runtime = app.state::<Mutex<Runtime>>();
            // let mut runtime = runtime.lock().unwrap();
            // runtime.set_main_scene(Box::new(DummyScene::default()));
        }
    }
}
