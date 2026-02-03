pub mod export_all_nodes_thumbnails;
pub use export_all_nodes_thumbnails::*;
pub mod export_image;
pub use export_image::*;
pub mod on_frontend_ready;
pub use on_frontend_ready::*;
pub mod preview_rect_changed;
pub use preview_rect_changed::*;
pub mod select_node;
pub use select_node::*;

#[macro_export]
macro_rules! generate_handler {
    () => {
        tauri::generate_handler![
            command::preview_rect_changed,
            command::select_node,
            command::on_frontend_ready,
            command::export_image,
            command::export_all_nodes_thumbnails,
        ]
    };
}
