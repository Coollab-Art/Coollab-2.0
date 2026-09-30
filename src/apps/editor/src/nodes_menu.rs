use crate::command::{CommandQueue, commands};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use compiler_frontend::nodeslib::{NodeDefinition, NodeDefinitionId, NodesLibrary};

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

/// The grid of every node the caller accepts. Returns the node the user picked,
/// if any.
///
/// `accepts` is how a menu is constrained to a role: the canvas menu takes
/// everything, a switcher's "+" takes only what can be a scene. It is a
/// question about the node itself - its pins - rather than about which list it
/// was filed under, so a node answers it whatever family it comes from.
pub fn nodes_menu(
    ui: &mut egui::Ui,
    library: &NodesLibrary,
    accepts: impl Fn(&NodeDefinition) -> bool,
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
            for tab in library.tabs() {
                let categories: Vec<(&str, Vec<&NodeDefinition>)> = tab
                    .categories
                    .iter()
                    .map(|category| {
                        let nodes: Vec<&NodeDefinition> =
                            category.nodes.iter().filter(|node| accepts(node)).collect();
                        (category.name.as_str(), nodes)
                    })
                    .filter(|(_, nodes)| !nodes.is_empty())
                    .collect();
                if categories.is_empty() {
                    continue; // A heading over nothing reads as a broken menu.
                }
                ui.heading(&tab.name);
                for (category_name, nodes) in categories {
                    ui.colored_label(egui::Color32::RED, category_name);
                    egui::Grid::new(("nodes_menu_grid", &tab.name, category_name))
                        .striped(false)
                        .show(ui, |ui| {
                            for (i, node) in nodes.iter().enumerate() {
                                if i % 3 == 0 && i != 0 {
                                    ui.end_row();
                                }
                                let response = node_ui(ui, &node.id.name);
                                if response.clicked() && picked.is_none() {
                                    picked = Some(node.id.clone());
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
        if let Some(definition) = nodes_menu(ui, nodes_lib, |_| true) {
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
        NodesMenuContext::Place => commands.push(commands::graph::AddNode {
            definition,
            pos: at,
        }),
        NodesMenuContext::CompleteWire(dangling) => {
            commands.push(commands::graph::AddNodeCompletingWire {
                definition,
                pos: at,
                dangling,
            })
        }
        NodesMenuContext::InsertIntoWire(wire) => {
            commands.push(commands::graph::InsertNodeIntoWire {
                definition,
                wire,
                center: at,
            })
        }
    }
}
