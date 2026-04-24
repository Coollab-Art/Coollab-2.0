use compiler::nodeslib::{NodeDefinitionId, NodesLibrary, Tab};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Generator,
    PostProcess,
}

fn node_ui(ui: &mut egui::Ui, node_name: &str) -> egui::Response {
    // Return a click-sensing response so callers can detect selection.
    let response = ui
        .scope(|ui| {
            ui.vertical_centered(|ui| {
                ui.add(
                    egui::Image::new(
                        "file://C:/Users/fouch/Pictures/vlcsnap-2025-10-16-09h57m20s821.png",
                    )
                    .fit_to_exact_size(egui::vec2(150.0, 150.0)),
                );
                ui.label(node_name);
            });
        })
        .response
        .interact(egui::Sense::click());
    response
}

pub fn nodes_menu(
    ui: &mut egui::Ui,
    nodes_lib: &NodesLibrary,
    kind: NodeKind,
) -> Option<NodeDefinitionId> {
    let tabs: &[Tab] = match kind {
        NodeKind::Generator => &nodes_lib.generators,
        NodeKind::PostProcess => &nodes_lib.post_process,
    };

    // Rendered once per frame. Finishing the loop (rather than returning early
    // on click) keeps the layout stable, matching the plan.
    let mut picked: Option<NodeDefinitionId> = None;

    for tab in tabs {
        ui.heading(&tab.name);
        egui::ScrollArea::new([false, true])
            .id_salt(("nodes_menu_scroll", &tab.name))
            .show(ui, |ui| {
                for category in &tab.categories {
                    ui.colored_label(egui::Color32::RED, &category.name);
                    egui::Grid::new(("nodes_menu_grid", &tab.name, &category.name))
                        .striped(false)
                        .show(ui, |ui| {
                            for (i, node) in category.nodes.iter().enumerate() {
                                if i % 3 == 0 && i != 0 {
                                    ui.end_row();
                                }
                                let response = node_ui(ui, &node.name);
                                if response.clicked() && picked.is_none() {
                                    picked = Some(NodeDefinitionId {
                                        tab: tab.name.clone(),
                                        category: category.name.clone(),
                                        name: node.name.clone(),
                                    });
                                }
                            }
                        });
                }
            });
    }

    picked
}
