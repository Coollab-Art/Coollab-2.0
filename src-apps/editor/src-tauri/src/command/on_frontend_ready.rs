use crate::event::{self, EmitableEvent};
use crate::prelude::*;
use ::runtime::*;
use compiler::nodeslib::NodesLibrary;
use std::sync::Mutex;
use std::time::Duration;
use tauri::Manager;

#[tauri::command]
pub fn on_frontend_ready(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Mutex<Runtime>>,
    nodes_lib: tauri::State<'_, Mutex<NodesLibrary>>,
    window: tauri::Window,
) {
    window.show().unwrap(); // The window is hidden at the beginning and only shown when frontend is ready, to avoid having a fully transparent window which is confusing
    {
        let nodes_lib = nodes_lib.lock().unwrap();
        event::InitNodesLibrary(&nodes_lib).emit(app.clone());
    }
    {
        let runtime = runtime.lock().unwrap();
        event::InitBlackboard(runtime.blackboard()).emit(app.clone());
    }

    {
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                // TODO move that loop to a separate file, eg "app_run"?
                tokio::time::sleep(Duration::from_millis(16)).await; // TODO why don't we sleep at the end of the loop? Why is the first frame delayed by 16ms?

                // TODO lock both preview_rect and runtime at the same time to avoid deadlock
                let runtime = app_handle.state::<Mutex<Runtime>>();
                let mut runtime = runtime.lock().unwrap();
                let preview_rect = app_handle.state::<Mutex<Option<PreviewRect>>>();
                let preview_rect = preview_rect.lock().unwrap();
                if let Some(preview_rect) = &*preview_rect {
                    if let Err(e) = runtime.update(preview_rect) {
                        event::LogMessage {
                            level: event::LogLevel::Error,
                            short_message: format!("Runtime update failed: {e}"),
                            details: "".into(),
                        }
                        .emit(app.clone());
                    }

                    // TODO proper way of telling the frontend that a variable has been updated, and figuring out which variables have changed
                    let time_var = runtime.blackboard().get("/Coollab/time").unwrap().clone();
                    drop(runtime);
                    event::SetVariable {
                        id: "/Coollab/time".to_owned(),
                        variable: time_var,
                    }
                    .emit(app_handle.clone())
                }
            }
        });
    }
}
