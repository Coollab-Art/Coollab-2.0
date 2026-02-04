use runtime::{runtime::SceneInstance, variables::Blackboard, wgpu_context::WgpuContext};
use std::{path::PathBuf, sync::Mutex};
use tauri::Manager;

#[tauri::command]
pub fn export_image(app: tauri::AppHandle, width: u32, height: u32, path: PathBuf) {
    let ctx = app.state::<Mutex<WgpuContext>>();
    let ctx = ctx.lock().unwrap();

    let blackboard = app.state::<Mutex<Blackboard>>();
    let blackboard = blackboard.lock().unwrap();

    let scene_instance = app.state::<Mutex<Option<SceneInstance>>>();
    let mut scene_instance = scene_instance.lock().unwrap();

    if scene_instance.is_none() {
        return; // TODO use ? to auto return, and have the Option log an error message
        // TODO but in this case, SceneInstance should not be an Option, we should always have one, a DummyScene by default
    }

    let mut exporter = runtime::image_exporter::ImageExporter::default(); // TODO keep the exporter alive to avoid recreating the gpu resources? But they might need to be recreated anyways

    exporter.export(
        &ctx,
        runtime::image_exporter::ImageFormat {
            extension: runtime::image_exporter::ImageExtension::PNG,
            width,
            height,
        },
        |texture, encoder| {
            scene_instance
                .as_mut()
                .unwrap()
                .render(texture, encoder, &ctx, &blackboard);
        },
        &path,
    );
}
