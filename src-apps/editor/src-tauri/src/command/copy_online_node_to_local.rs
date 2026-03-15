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
    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Failed to create destination directory: {e}"))?;

    // Write .fs file
    let fs_dest = dest_dir.join(to_snake_case_filename(&shader_name));
    std::fs::write(&fs_dest, &fs_content)
        .map_err(|e| format!("Failed to write shader file: {e}"))?;

    // Write .vs file if present
    if let Some(vs_content) = &vs_content {
        let base = shader_name.strip_suffix(".fs").unwrap_or(&shader_name);
        let vs_dest = dest_dir.join(to_snake_case_filename(&format!("{base}.vs")));
        std::fs::write(&vs_dest, vs_content)
            .map_err(|e| format!("Failed to write vertex shader file: {e}"))?;
    }

    // Download IMPORTED images (only for GitHub shaders — community shaders don't have repo files)
    if entry.source == ShaderSource::Official {
        let shader_dir = entry
            .github_fs_path
            .as_ref()
            .and_then(|p| p.rsplit_once('/').map(|(dir, _)| dir))
            .unwrap_or("");
        let parsed_isf = compiler::isf::parse_isf(&fs_content).map_err(|e| e.to_string())?;
        if let Some(imported) = &parsed_isf.meta.IMPORTED {
            for (_name, img) in imported {
                let repo_image_path = normalize_path(&format!("{shader_dir}/{}", img.PATH));
                let image_bytes = github_isf::fetch_raw_file_bytes(&repo_image_path).await?;
                let local_path = dest_dir.join(&img.PATH);
                if let Some(parent) = local_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        format!("Failed to create directory for imported image: {e}")
                    })?;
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
fn to_snake_case_filename(name: &str) -> String {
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
