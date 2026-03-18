use tauri::Manager;
use crate::{
    command::{export_image, select_node},
};
use compiler::nodeslib::NodesLibrary;
use std::sync::Mutex;

#[tauri::command]
pub fn export_all_nodes_thumbnails(app: tauri::AppHandle) {
    let node_lib = app.state::<Mutex<NodesLibrary>>();
    let node_lib = node_lib.lock().unwrap();

    for tab in &node_lib.tabs {
        // TODO tabs categories and nodes should not be public, we should just have an iterator over all the nodes
        for cat in &tab.categories {
            for node in &cat.nodes {
                select_node(app.clone(), node.content.clone(), "2D\\Test ISF".into(), node.name.clone()); // TODO just create a scene here, and give it the right texture format, not the one of the swapchain
                export_image(
                    app.clone(),
                    150,
                    150,
                    format!("C:/Users/fouch/Downloads/{}.png", node.name).into(),
                );
            }
        }
    }
}
