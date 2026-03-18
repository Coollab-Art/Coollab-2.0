pub mod copy_online_node_to_local;
pub use copy_online_node_to_local::*;
pub mod export_all_nodes_thumbnails;
pub use export_all_nodes_thumbnails::*;
pub mod export_image;
pub use export_image::*;
pub mod fetch_online_shaders;
pub use fetch_online_shaders::*;
pub mod on_frontend_ready;
pub use on_frontend_ready::*;
pub mod preview_rect_changed;
pub use preview_rect_changed::*;
pub mod select_node;
pub use select_node::*;
pub mod select_online_node;
pub use select_online_node::*;

use std::path::{Path, PathBuf};
use tauri::path::BaseDirectory;
use tauri::Manager;

pub fn fallback_image_path(app: &tauri::AppHandle) -> PathBuf {
    if cfg!(debug_assertions) {
        Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res/test_image.png")
    } else {
        app.path()
            .resolve("res/test_image.png", BaseDirectory::Resource)
            .unwrap()
    }
}

#[macro_export]
macro_rules! generate_handler {
    () => {
        tauri::generate_handler![
            command::preview_rect_changed,
            command::select_node,
            command::select_online_node,
            command::on_frontend_ready,
            command::export_image,
            command::export_all_nodes_thumbnails,
            command::fetch_online_shaders,
            command::fetch_more_online_shaders,
            command::copy_online_node_to_local,
        ]
    };
}
