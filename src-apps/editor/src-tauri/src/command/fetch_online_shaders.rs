use crate::github_isf::{self, OnlineShaderIndex};
use serde::Serialize;
use std::sync::Mutex;
use tauri::Manager;

#[derive(Serialize)]
pub struct OnlineShaderInfo {
    name: String,
    has_vertex_shader: bool,
}

#[tauri::command]
pub async fn fetch_online_shaders(
    app: tauri::AppHandle,
) -> Result<Vec<OnlineShaderInfo>, String> {
    // Check if we have a cached index that's still fresh
    {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        if let Some(index) = index.as_ref() {
            if !index.is_expired() {
                return Ok(index
                    .shaders
                    .iter()
                    .map(|s| OnlineShaderInfo {
                        name: s.name.clone(),
                        has_vertex_shader: s.vs_path.is_some(),
                    })
                    .collect());
            }
        }
    }

    // Fetch fresh index
    let new_index = github_isf::fetch_shader_index().await?;
    let result = new_index
        .shaders
        .iter()
        .map(|s| OnlineShaderInfo {
            name: s.name.clone(),
            has_vertex_shader: s.vs_path.is_some(),
        })
        .collect();

    let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
    *index_state.lock().unwrap() = Some(new_index);

    Ok(result)
}
