use crate::github_isf::{self, OnlineShaderIndex, ShaderSource};
use std::path::Path;
use std::sync::Mutex;
use tauri::Manager;
use tauri::path::BaseDirectory;

#[tauri::command]
pub async fn copy_online_node_to_local(
    app: tauri::AppHandle,
    shader_name: String,
    source: ShaderSource,
) -> Result<(), String> {
    // Look up the shader in the cached index
    let entry = {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        let index = index.as_ref().ok_or("Online shader index not loaded")?;
        index
            .find(&shader_name, source)
            .ok_or(format!("Shader '{shader_name}' not found in online index"))?
            .clone()
    };

    // Fetch content
    let (fs_content, vs_content) = github_isf::fetch_shader_content(&entry).await?;

    // Save to the test runner's `failing` folder so we can investigate and fix later
    let dest_dir = if cfg!(debug_assertions) {
        Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("../../tests/test-files/failing")
    } else {
        app.path()
            .resolve("res/Nodes", BaseDirectory::Resource)
            .unwrap()
            .join("2D")
            .join("Test ISF")
    };

    super::select_online_node::save_shader_to_directory(
        &entry,
        &shader_name,
        &fs_content,
        vs_content.as_deref(),
        &dest_dir,
    )
    .await
}
