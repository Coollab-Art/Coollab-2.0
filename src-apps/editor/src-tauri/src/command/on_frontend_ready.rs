use crate::event::{self, EmitableEvent};
use compiler::nodeslib::NodesLibrary;
use runtime::runtime::{Output, PreviewRect, Runtime};
use runtime::variables::Blackboard;
use runtime::wgpu_context::WgpuContext;
use std::sync::Mutex;
use std::time::Duration;
use tauri::Manager;

#[tauri::command]
pub fn on_frontend_ready(
    app: tauri::AppHandle,
    blackboard: tauri::State<'_, Mutex<Blackboard>>,
    nodes_lib: tauri::State<'_, Mutex<NodesLibrary>>,
    window: tauri::Window,
) {
    window.show().unwrap(); // The window is hidden at the beginning and only shown when frontend is ready, to avoid having a fully transparent window which is confusing
    {
        let nodes_lib = nodes_lib.lock().unwrap();
        event::InitNodesLibrary(&nodes_lib).emit(app.clone());
    }
    {
        let blackboard = blackboard.lock().unwrap();
        event::InitBlackboard(&blackboard).emit(app.clone());
    }

    {
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                // TODO move that loop to a separate file, eg "app_run"?
                tokio::time::sleep(Duration::from_millis(16)).await; // TODO why don't we sleep at the end of the loop? Why is the first frame delayed by 16ms?

                let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                let wgpu_context = wgpu_context.lock().unwrap(); // TODO lock both wgpu_context and runtime at the same time to avoid deadlock

                let runtime = app_handle.state::<Mutex<Runtime>>();
                let mut runtime = runtime.lock().unwrap();
                let preview_rect = app_handle.state::<Mutex<Option<PreviewRect>>>();
                let preview_rect = preview_rect.lock().unwrap();
                if let Some(preview_rect) = &*preview_rect {
                    let output = app_handle.state::<Mutex<Output>>();
                    let mut output = output.lock().unwrap();
                    let blackboard = app_handle.state::<Mutex<Blackboard>>();
                    let mut blackboard = blackboard.lock().unwrap();

                    runtime.on_frame_begin(&mut blackboard);
                    runtime.render(
                        &wgpu_context,
                        &blackboard,
                        preview_rect.w as u32,
                        preview_rect.h as u32,
                    );
                    output.present(
                        &wgpu_context,
                        preview_rect,
                        runtime.get_output_texture_view(),
                    );
                    runtime.on_frame_end(&mut blackboard);
                    let time_var = blackboard.get("/Coollab/time").unwrap().clone();
                    drop(blackboard); // To avoid deadlock when emitting the set_variable event 
                    event::SetVariable {
                        id: "/Coollab/time".to_owned(),
                        variable: time_var, // TODO proper way of telling the frontend that a variable has been updated, and figuring out which variables have changed
                    }
                    .emit(app_handle.clone())
                }
            }
        });
    }
}
