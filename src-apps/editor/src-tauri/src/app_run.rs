#![allow(clippy::single_match)]
use runtime::wgpu_context::WgpuContext;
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
                let wgpu_context = app.state::<Mutex<WgpuContext>>();
                let mut wgpu_context = wgpu_context.lock().unwrap();
                wgpu_context.resize(new_size.width, new_size.height);
            }
        }
        _ => (),
    }
}
