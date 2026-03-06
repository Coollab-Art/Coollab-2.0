use crate::event;
use crate::event::EmitableEvent;
use crate::github_isf::{self, OnlineShaderIndex, ShaderSource};
use ::runtime::*;
use compiler::compile_isf::compile_isf;
use compiler::isf;
use std::path::Path;
use std::sync::Mutex;
use tauri::Manager;
use tauri::path::BaseDirectory;

#[tauri::command]
pub async fn select_online_node(
    app: tauri::AppHandle,
    shader_name: String,
    source: ShaderSource,
) {
    if let Err(e) = select_online_node_impl(&app, &shader_name, source).await {
        event::LogMessage {
            level: event::LogLevel::Error,
            short_message: format!("Failed to load online shader \"{shader_name}\""),
            details: e,
        }
        .emit(app);
    }
}

async fn select_online_node_impl(
    app: &tauri::AppHandle,
    shader_name: &str,
    source: ShaderSource,
) -> Result<(), String> {
    // Look up the shader in the cached index
    let entry = {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        let index = index.as_ref().ok_or("Online shader index not loaded")?;
        index
            .find(shader_name, source)
            .ok_or(format!("Shader '{shader_name}' not found in online index"))?
            .clone()
    };

    // Fetch .fs (and .vs) content from the appropriate source
    let (fs_content, vs_content) = github_isf::fetch_shader_content(&entry).await?;

    // For GitHub shaders: download IMPORTED images to a temp directory
    let folder_path = if entry.source == ShaderSource::Official {
        download_imported_images_to_temp(&entry, &fs_content).await?
    } else {
        // Community shaders from editor.isf.video don't have IMPORTED image files available
        None
    };

    let fallback_image_path = resolve_fallback_image_path(app);

    let app_clone = app.clone();
    match compile_isf(
        folder_path.as_deref(),
        &fs_content,
        shader_name,
        vs_content.as_deref(),
        &fallback_image_path,
        |id, variable| {
            event::SetVariable { id, variable }.emit(app_clone.clone());
        },
    ) {
        Ok((graph_desc, output_node_id)) => {
            let runtime = app.state::<Mutex<Runtime>>();
            let mut runtime = runtime.lock().unwrap();
            runtime
                .set_runtime_graph(&graph_desc, output_node_id)
                .map_err(|e| format!("Failed to set runtime graph: {e}"))?;
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Downloads IMPORTED images to a temp directory for GitHub shaders.
/// Returns the folder path if any images were downloaded.
async fn download_imported_images_to_temp(
    entry: &github_isf::OnlineShaderEntry,
    fs_content: &str,
) -> Result<Option<std::path::PathBuf>, String> {
    let temp_dir = std::env::temp_dir().join("coollab_online_shaders");
    let shader_dir = entry
        .github_fs_path
        .as_ref()
        .and_then(|p| p.rsplit_once('/').map(|(dir, _)| dir))
        .unwrap_or("");

    let parsed_isf = isf::parse_isf(fs_content).map_err(|e| e.to_string())?;
    let has_imported = parsed_isf
        .meta
        .IMPORTED
        .as_ref()
        .is_some_and(|m| !m.is_empty());

    if !has_imported {
        return Ok(None);
    }

    if let Some(imported) = &parsed_isf.meta.IMPORTED {
        for (_name, img) in imported {
            let repo_image_path = normalize_path(&format!("{shader_dir}/{}", img.PATH));
            let image_bytes = github_isf::fetch_raw_file_bytes(&repo_image_path).await?;
            let local_path = temp_dir.join(shader_dir).join(&img.PATH);
            if let Some(parent) = local_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create temp directory: {e}"))?;
            }
            std::fs::write(&local_path, &image_bytes)
                .map_err(|e| format!("Failed to write temp image: {e}"))?;
        }
    }

    Ok(Some(temp_dir.join(shader_dir)))
}

fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            other => parts.push(other),
        }
    }
    parts.join("/")
}

pub fn resolve_fallback_image_path(app: &tauri::AppHandle) -> std::path::PathBuf {
    if cfg!(debug_assertions) {
        Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("res/Nodes/2D/testpattern-1.png")
    } else {
        app.path()
            .resolve("res/Nodes/2D/testpattern-1.png", BaseDirectory::Resource)
            .unwrap()
    }
}
