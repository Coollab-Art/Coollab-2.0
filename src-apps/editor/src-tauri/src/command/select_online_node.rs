use crate::event;
use crate::event::EmitableEvent;
use crate::github_isf::{self, OnlineShaderEntry, OnlineShaderIndex, ShaderSource};
use ::runtime::*;
use compiler::compile_isf::compile_isf;
use compiler::isf;
use std::path::Path;
use std::sync::Mutex;
use tauri::Manager;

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

    // Save shader files (and IMPORTED images for official shaders) to a temp directory
    let temp_dir = std::env::temp_dir().join("coollab_online_shaders");
    let folder_name = to_snake_case_filename(
        shader_name.strip_suffix(".fs").unwrap_or(shader_name),
    );
    let dest_dir = temp_dir.join(&folder_name);
    let snake_case_name = to_snake_case_filename(shader_name);
    save_shader_to_directory(&entry, shader_name, &fs_content, vs_content.as_deref(), &dest_dir)
        .await?;

    let fallback_image = super::fallback_image_path(app);
    let app_clone = app.clone();
    match compile_isf(
        &dest_dir,
        &fs_content,
        &snake_case_name,
        &fallback_image,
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

/// Saves shader files (.fs, .vs) and IMPORTED images to `dest_dir`.
/// For official GitHub shaders, IMPORTED images are downloaded from the repo.
pub(super) async fn save_shader_to_directory(
    entry: &OnlineShaderEntry,
    shader_name: &str,
    fs_content: &str,
    vs_content: Option<&str>,
    dest_dir: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create directory: {e}"))?;

    // Write .fs file
    let fs_dest = dest_dir.join(to_snake_case_filename(shader_name));
    std::fs::write(&fs_dest, fs_content)
        .map_err(|e| format!("Failed to write shader file: {e}"))?;

    // Write .vs file if present
    if let Some(vs_content) = vs_content {
        let base_name = shader_name.strip_suffix(".fs").unwrap_or(shader_name);
        let vs_dest = dest_dir.join(to_snake_case_filename(&format!("{base_name}.vs")));
        std::fs::write(&vs_dest, vs_content)
            .map_err(|e| format!("Failed to write vertex shader file: {e}"))?;
    }

    // Download IMPORTED images (only for official GitHub shaders — community shaders don't have repo files)
    if entry.source == ShaderSource::Official {
        let shader_dir = entry
            .github_fs_path
            .as_ref()
            .and_then(|p| p.rsplit_once('/').map(|(dir, _)| dir))
            .unwrap_or("");
        let parsed_isf = isf::parse_isf(fs_content).map_err(|e| e.to_string())?;
        if let Some(imported) = &parsed_isf.meta.IMPORTED {
            for img in imported.values() {
                let repo_image_path = normalize_path(&format!("{shader_dir}/{}", img.PATH));
                let image_bytes = github_isf::fetch_raw_file_bytes(&repo_image_path).await?;
                let local_path = dest_dir.join(&img.PATH);
                if let Some(parent) = local_path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("Failed to create directory for imported image: {e}"))?;
                }
                std::fs::write(&local_path, &image_bytes)
                    .map_err(|e| format!("Failed to write imported image: {e}"))?;
            }
        }
    }

    Ok(())
}

/// Converts a shader filename to snake_case, keeping only ASCII letters, digits, and underscores.
/// Preserves the file extension. E.g. "GLOBAL VECTOR ENGINE: 20 Scenes.fs" -> "global_vector_engine_20_scenes.fs"
/// Its both because we like snake_case, but also this removes characters that would be invalid in file names (eg `:`)
pub(super) fn to_snake_case_filename(name: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let snake: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    // Collapse multiple underscores and trim leading/trailing underscores
    let snake: String = snake
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if extension.is_empty() {
        snake
    } else {
        format!("{snake}.{extension}")
    }
}

pub(super) fn normalize_path(path: &str) -> String {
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

/// Deletes cached online shader directories older than 7 days.
pub fn cleanup_old_online_shader_cache() {
    let temp_dir = std::env::temp_dir().join("coollab_online_shaders");
    let entries = match std::fs::read_dir(&temp_dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let max_age = std::time::Duration::from_secs(7 * 24 * 3600);
    for entry in entries.flatten() {
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .and_then(|t| t.elapsed().map_err(std::io::Error::other));
        if let Ok(age) = age && age > max_age {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}
