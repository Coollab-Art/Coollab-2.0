#![allow(clippy::single_match)]
use runtime::Runtime;
use std::sync::Mutex;
use tauri::{Manager, RunEvent, WindowEvent};
use utils::ImageSize;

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
                runtime.resize(ImageSize {
                    // TODO should impl From<PhysicalSize>
                    width: new_size.width,
                    height: new_size.height,
                });
            }
        }
        _ => (),
    }
}
