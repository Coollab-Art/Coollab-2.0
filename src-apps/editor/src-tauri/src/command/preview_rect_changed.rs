use runtime::runtime::PreviewRect;
use std::sync::Mutex;
use utils::Rect;

#[tauri::command]
pub fn preview_rect_changed(
    preview_rect: tauri::State<'_, Mutex<Option<PreviewRect>>>,
    window: tauri::Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let scale_factor = window.scale_factor().unwrap_or(1.0) as f32;
    let mut preview_rect = preview_rect.lock().unwrap();
    *preview_rect = Some(PreviewRect(Rect {
        x: x * scale_factor,
        y: y * scale_factor,
        w: w * scale_factor,
        h: h * scale_factor,
    }));
}
