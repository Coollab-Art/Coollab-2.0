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
    let cached = {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        match index.as_ref() {
            Some(index) if !index.is_expired() => {
                Some((index.shaders.clone(), index.community_has_more))
            }
            _ => None,
        }
    };
    if let Some((shaders, has_more)) = cached {
        emit_batch(&app, &shaders);
        event::OnlineShadersDone { has_more }.emit(app);
        return;
    }

    // Initialize cache immediately so shaders are available as soon as they arrive
    {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        *index_state.lock().unwrap() = Some(OnlineShaderIndex {
            shaders: Vec::new(),
            fetched_at: Instant::now(),
            community_skip: 0,
            community_has_more: true,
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

    // ISF editor (community) — fetch only the first page, more loaded on demand
    let community_has_more = match github_isf::fetch_isf_editor_shaders_page(0).await {
        Ok((shaders, has_more)) => {
            let count = shaders.len();
            emit_batch(&app, &shaders);
            append_to_cache(&app, shaders);
            update_pagination_state(&app, count, has_more);
            has_more
        }
        Err(e) => {
            tracing::warn!("Failed to fetch ISF editor shaders: {e}");
            update_pagination_state(&app, 0, false);
            false
        }
    };

    event::OnlineShadersDone {
        has_more: community_has_more,
    }
    .emit(app);
}

/// Fetches the next page of community shaders. Called when the user scrolls near the bottom.
#[tauri::command]
pub async fn fetch_more_online_shaders(app: tauri::AppHandle) {
    let (skip, has_more) = {
        let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
        let index = index_state.lock().unwrap();
        match index.as_ref() {
            Some(index) => (index.community_skip, index.community_has_more),
            None => return,
        }
    };
    if !has_more {
        return;
    }

    match github_isf::fetch_isf_editor_shaders_page(skip).await {
        Ok((shaders, more)) => {
            let count = shaders.len();
            emit_batch(&app, &shaders);
            append_to_cache(&app, shaders);
            update_pagination_state(&app, count, more);
            event::OnlineShadersDone { has_more: more }.emit(app);
        }
        Err(e) => {
            tracing::warn!("Failed to fetch more shaders (skip={skip}): {e}");
            event::OnlineShadersDone { has_more: false }.emit(app);
        }
    }
}

fn update_pagination_state(app: &tauri::AppHandle, fetched_count: usize, has_more: bool) {
    let index_state = app.state::<Mutex<Option<OnlineShaderIndex>>>();
    if let Some(index) = index_state.lock().unwrap().as_mut() {
        index.community_skip += fetched_count;
        index.community_has_more = has_more;
    }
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
