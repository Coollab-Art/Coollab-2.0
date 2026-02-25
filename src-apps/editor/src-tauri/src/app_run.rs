#![allow(clippy::single_match)]
use runtime::Runtime;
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
                let mut runtime = runtime.lock().unwrap();
                runtime.wgpu_mut().resize(new_size.width, new_size.height);
            }
        }
        _ => (),
    }
}
