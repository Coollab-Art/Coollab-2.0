use nodeslib::*;
use notify::{Event, RecursiveMode, Result, Watcher};
use std::fs;
use std::path::Path;
use std::sync::mpsc;

fn main() -> Result<()> {
    let path = Path::new("C:/Dev/Coollab-2.0/src-tauri/res/Nodes");

    let mut library = NodeLibrary::new();

    for tab_entry in fs::read_dir(&path)? {
        let tab_entry = tab_entry?;
        if !tab_entry.path().is_dir() {
            continue;
        }
        let mut tab = Tab::new(tab_entry.file_name().into_string().unwrap());

        for category_entry in fs::read_dir(&tab_entry.path())? {
            let category_entry = category_entry?;
            if !category_entry.path().is_dir() {
                continue;
            }
            let mut category = Category::new(category_entry.file_name().into_string().unwrap());

            for node_entry in fs::read_dir(&category_entry.path())? {
                let node_entry = node_entry?;
                if node_entry.path().extension().and_then(|e| e.to_str()) != Some("clbnode") {
                    continue;
                }
                let node = Node::new(
                    node_entry
                        .path()
                        .file_stem()
                        .unwrap()
                        .to_os_string()
                        .into_string()
                        .unwrap(),
                );
                category.add_node(node);
            }
            tab.add_category(category);
        }
        library.add_tab(tab);
    }

    println!("{:#?}", serde_json::to_string(&library));

    Ok(())
}
