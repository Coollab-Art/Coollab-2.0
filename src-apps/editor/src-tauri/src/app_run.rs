#![allow(clippy::single_match)]
use runtime::{Runtime, WgpuContext};
use std::sync::Mutex;
use tauri::{Manager, RunEvent, WindowEvent};

pub fn app_run(app: &tauri::AppHandle, event: RunEvent) {
    match event {
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Resized(new_size),
            ..
        } => {
            if label == "main" {
                let runtime = app.state::<Mutex<Runtime>>();
                let runtime = runtime.lock().unwrap();
                let ctx = runtime.get_context();
                let mut wgpu = ctx.lock_wgpu_mut();
                wgpu.resize(new_size.width, new_size.height);
            }
        }
        _ => (),
    }
}
