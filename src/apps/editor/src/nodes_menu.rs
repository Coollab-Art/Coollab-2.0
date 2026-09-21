use crate::command::{CommandQueue, commands};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use compiler_frontend::nodeslib::{Node, NodeDefinitionId, NodesLibrary, Tab};
use std::collections::BTreeMap;

/// Placeholder until nodes carry real thumbnails (see `Roadmap Dev.md`,
/// "Generate node thumbnails"). The hue is derived from the name so a node
/// keeps the same swatch between frames and is easy to re-find in the grid.
fn thumbnail_placeholder(ui: &mut egui::Ui, node_name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let hue = utils::stable_hash(node_name) as f32 / u64::MAX as f32;
    let color = egui::Color32::from(egui::ecolor::Hsva::new(hue, 0.5, 0.35, 1.0));
    ui.painter().rect_filled(rect, 4.0, color);
}

fn node_ui(ui: &mut egui::Ui, node_name: &str) -> egui::Response {
    // Return a click-sensing response so callers can detect selection.
    ui.scope(|ui| {
        ui.vertical_centered(|ui| {
            thumbnail_placeholder(ui, node_name, 150.0);
            ui.label(node_name);
        });
    })
    .response
    .interact(egui::Sense::click())
}

/// One category's nodes, gathered from however many `Tab`s contributed them.
type NodesByCategory<'a> = BTreeMap<&'a str, Vec<&'a Node>>;

/// Collapse the tabs by name, so a tab (and a category within it) appears once
/// however many lists it came from.
///
/// The library splits its tabs across `generators` and `post_process` and the
/// *same* tab and category names appear in both - `2D` > `Test ISF` holds some
/// of each. That split is a filter, not something to show, so an unconstrained
/// menu wants them gathered. Drawing them as they come would head each one
/// twice and, because the widget ids are keyed on those names, collide in egui.
/// Sorted by name throughout, matching how the library orders its own entries.
fn merge_by_name<'a>(
    tabs: impl IntoIterator<Item = &'a Tab>,
) -> BTreeMap<&'a str, NodesByCategory<'a>> {
    let mut merged: BTreeMap<&str, NodesByCategory<'a>> = BTreeMap::new();
    for tab in tabs {
        let categories = merged.entry(tab.name.as_str()).or_default();
        for category in &tab.categories {
            categories
                .entry(category.name.as_str())
                .or_default()
                .extend(category.nodes.iter());
        }
    }
    // Two lists each sorted by name don't concatenate into a sorted one.
    for categories in merged.values_mut() {
        for nodes in categories.values_mut() {
            nodes.sort_by(|a, b| a.name.cmp(&b.name));
        }
    }
    merged
}

/// The grid of every node in `tabs`. Returns the node the user picked, if any.
/// Callers choose which tabs to show: the canvas menu passes both library
/// lists, a role-constrained menu (a switcher's "+") passes only what it
/// accepts. Takes an iterator because the library keeps generators and
/// post-process in two `Vec`s, and there is no slice spanning both.
pub fn nodes_menu<'a>(
    ui: &mut egui::Ui,
    tabs: impl IntoIterator<Item = &'a Tab>,
) -> Option<NodeDefinitionId> {
    // Rendered once per frame. Finishing the loop (rather than returning early
    // on click) keeps the layout stable, matching the plan.
    let mut picked: Option<NodeDefinitionId> = None;

    // TODO(Editor) a `Tab` should be an actual tab the user switches between,
    // not a heading in one long scroll - the menu is meant to be the UI view of
    // the nodes library, and is currently discarding the structure the library
    // hands it. See [[Nodes Menu, Categories]].
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_scroll")
        .show(ui, |ui| {
            for (tab_name, categories) in merge_by_name(tabs) {
                ui.heading(tab_name);
                for (category_name, nodes) in categories {
                    ui.colored_label(egui::Color32::RED, category_name);
                    egui::Grid::new(("nodes_menu_grid", tab_name, category_name))
                        .striped(false)
                        .show(ui, |ui| {
                            for (i, node) in nodes.iter().enumerate() {
                                if i % 3 == 0 && i != 0 {
                                    ui.end_row();
                                }
                                let response = node_ui(ui, &node.name);
                                if response.clicked() && picked.is_none() {
                                    picked = Some(NodeDefinitionId {
                                        tab: tab_name.to_owned(),
                                        category: category_name.to_owned(),
                                        name: node.name.clone(),
                                    });
                                }
                            }
                        });
                }
            }
        });

    picked
}

/// The nodes menu, centred on screen and covering most of it - the shape
/// `Editor.md` asks for. A `Modal` rather than a popup: it dims the backdrop
/// and handles Escape and click-outside itself. Picking a node issues the
/// command the menu was opened for; the menu itself changes nothing.
pub fn show_nodes_menu_modal(
    ctx: &egui::Context,
    nodes_lib: &NodesLibrary,
    request: &mut Option<NodesMenuRequest>,
    commands: &mut CommandQueue,
) {
    const SCREEN_FRACTION: f32 = 0.8;

    if request.is_none() {
        return;
    }
    let size = ctx.content_rect().size() * SCREEN_FRACTION;

    let mut picked = None;
    let response = egui::Modal::new(egui::Id::new("nodes_menu_modal")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        let tabs = nodes_lib
            .generators
            .iter()
            .chain(nodes_lib.post_process.iter());
        if let Some(definition) = nodes_menu(ui, tabs) {
            picked = Some(definition);
            ui.close();
        }
    });
    // The back button is where a mouse says "dismiss", and egui's Modal only
    // knows about Escape and clicking outside.
    let dismissed = ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Extra1));
    if picked.is_none() && !response.should_close() && !dismissed {
        return;
    }
    let Some(NodesMenuRequest { context, at }) = request.take() else {
        return;
    };
    let Some(definition) = picked else {
        return;
    };
    match context {
        NodesMenuContext::Place => commands.push(commands::AddNode {
            definition,
            pos: at,
        }),
        NodesMenuContext::CompleteWire(dangling) => commands.push(commands::AddNodeCompletingWire {
            definition,
            pos: at,
            dangling,
        }),
        NodesMenuContext::InsertIntoWire(wire) => commands.push(commands::InsertNodeIntoWire {
            definition,
            wire,
            center: at,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_frontend::nodeslib::Category;

    fn tab(name: &str, category: &str, node_names: &[&str]) -> Tab {
        Tab {
            name: name.to_owned(),
            categories: vec![Category {
                name: category.to_owned(),
                nodes: node_names
                    .iter()
                    .map(|node_name| {
                        Node::new(
                            (*node_name).to_owned(),
                            "/*\n{\"DESCRIPTION\":\"\",\"CATEGORIES\":[],\"INPUTS\":[]}\n*/\nvoid main() {}\n"
                                .to_owned(),
                        )
                        .unwrap()
                    })
                    .collect(),
            }],
        }
    }

    /// The library holds the same tab and category name in both of its lists,
    /// so without merging the menu heads them twice and the grids collide on
    /// their egui id.
    #[test]
    fn a_tab_present_in_both_lists_appears_once() {
        let generators = tab("2D", "Test ISF", &["alpha.fs", "zebra.fs"]);
        let post_process = tab("2D", "Test ISF", &["blur.fs"]);

        let merged = merge_by_name([&generators, &post_process]);

        assert_eq!(merged.len(), 1);
        let categories = &merged["2D"];
        assert_eq!(categories.len(), 1);
        let names: Vec<&str> = categories["Test ISF"]
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        // Sorted across both lists, not one list's nodes then the other's.
        assert_eq!(names, vec!["alpha.fs", "blur.fs", "zebra.fs"]);
    }

    #[test]
    fn distinct_tabs_and_categories_stay_separate() {
        let two_d = tab("2D", "Noise", &["a.fs"]);
        let three_d = tab("3D", "Noise", &["b.fs"]);

        let merged = merge_by_name([&two_d, &three_d]);

        assert_eq!(merged.len(), 2);
        assert!(merged.contains_key("2D"));
        assert!(merged.contains_key("3D"));
    }
}
