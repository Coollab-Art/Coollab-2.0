use crate::event;
use crate::event::EmitableEvent;
use crate::github_isf::{self, OnlineShaderEntry, OnlineShaderIndex};
use std::sync::Mutex;
use std::time::Instant;
use tauri::Manager;

/// Triggers fetching of online shaders. Results are streamed via `online_shaders_batch` events.
/// Emits `online_shaders_done` when all sources have been fetched.
#[tauri::command]
pub async fn fetch_online_shaders(app: tauri::AppHandle) {
    // Check if we have a cached index that's still fresh
    let cached_shaders = {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        match index.as_ref() {
            Some(index) if !index.is_expired() => Some(index.shaders.clone()),
            _ => None,
        }
    };
    if let Some(shaders) = cached_shaders {
        emit_batch(&app, &shaders);
        event::OnlineShadersDone.emit(app);
        return;
    }

    // Initialize cache immediately so shaders are available as soon as they arrive
    {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        *index_state.lock().unwrap() = Some(OnlineShaderIndex {
            shaders: Vec::new(),
            fetched_at: Instant::now(),
        });
    }

    // Fetch fresh data, streaming batches as they arrive
    // GitHub (official) — single request, emit as one batch
    match github_isf::fetch_github_shaders().await {
        Ok(shaders) => {
            emit_batch(&app, &shaders);
            append_to_cache(&app, shaders);
        }
        Err(e) => {
            tracing::warn!("Failed to fetch GitHub shaders: {e}");
        }
    }

    // ISF editor (community) — paginated, emit each page as a batch
    let mut skip = 0;
    loop {
        match github_isf::fetch_isf_editor_shaders_page(skip).await {
            Ok((shaders, has_more)) => {
                emit_batch(&app, &shaders);
                let count = shaders.len();
                append_to_cache(&app, shaders);
                if !has_more {
                    break;
                }
                skip += count;
            }
            Err(e) => {
                tracing::warn!("Failed to fetch ISF editor shaders (skip={skip}): {e}");
                break;
            }
        }
    }

    event::OnlineShadersDone.emit(app);
}

fn append_to_cache(app: &tauri::AppHandle, shaders: Vec<OnlineShaderEntry>) {
    let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
    index_state
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .shaders
        .extend(shaders);
}

fn emit_batch(app: &tauri::AppHandle, shaders: &[OnlineShaderEntry]) {
    event::OnlineShadersBatch {
        shaders: shaders
            .iter()
            .map(|s| event::OnlineShaderInfo {
                name: s.name.clone(),
                has_vertex_shader: s.has_vertex_shader,
                source: s.source,
            })
            .collect(),
    }
    .emit(app.clone());
}
