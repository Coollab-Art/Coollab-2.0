use std::path::PathBuf;

#[tauri::command]
pub fn export_image(app: tauri::AppHandle, width: u32, height: u32, path: PathBuf) {
    todo!();
    // TODO
    // let runtime = app.state::<Mutex<Runtime>>();
    // let mut runtime = runtime.lock().unwrap();
    // let image_data = runtime.render_to_image(ImageSize { width, height })?;
    // let image = runtime.to_cpu_image_rgba8(&image_data)?;
    // image.save(&path)?;
}
