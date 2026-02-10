use runtime::runtime::Runtime;
use runtime::{variables::Blackboard, wgpu_context::WgpuContext};
use std::{path::PathBuf, sync::Mutex};
use tauri::Manager;

#[tauri::command]
pub fn export_image(app: tauri::AppHandle, width: u32, height: u32, path: PathBuf) {
    let ctx = app.state::<Mutex<WgpuContext>>();
    let ctx = ctx.lock().unwrap();
    let blackboard = app.state::<Mutex<Blackboard>>();
    let blackboard = blackboard.lock().unwrap();
    let runtime = app.state::<Mutex<Runtime>>();
    let mut runtime = runtime.lock().unwrap();

    runtime.render(&ctx, &blackboard, width, height);

    let mut exporter = runtime::image_exporter::ImageExporter::default(); // TODO keep the exporter alive to avoid recreating the gpu resources? But they might need to be recreated anyways if the size / format changes
    exporter.export(
        &ctx,
        runtime::image_exporter::ImageFormat {
            extension: runtime::image_exporter::ImageExtension::PNG,
            width,
            height,
        },
        runtime.get_output_texture_view(),
        &path,
    );
}
