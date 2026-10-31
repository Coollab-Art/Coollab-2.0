use crate::command::{CommandQueue, commands};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use compiler_frontend::scene_library::{
    LibraryEntry, LibraryEntryId, NodeDefinition, SceneLibrary,
};

/// One node of the menu: its thumbnail over its name, clickable as a whole.
/// One widget rather than a thumbnail and a label in a clickable scope, so no
/// part of it takes the click for itself, and it says what it is to AccessKit.
fn node_ui(ui: &mut egui::Ui, node_name: &str) -> egui::Response {
    const THUMBNAIL_SIZE: f32 = 150.0;

    let galley = ui.painter().layout_no_wrap(
        node_name.to_owned(),
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let spacing = ui.spacing().item_spacing.y;
    let size = egui::vec2(
        THUMBNAIL_SIZE.max(galley.size().x),
        THUMBNAIL_SIZE + spacing + galley.size().y,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, node_name));

    let thumbnail = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + THUMBNAIL_SIZE / 2.0),
        egui::Vec2::splat(THUMBNAIL_SIZE),
    );
    // Placeholder until nodes carry real thumbnails (see `Roadmap Dev.md`,
    // "Generate node thumbnails"). The hue is derived from the name so a node
    // keeps the same swatch between frames and is easy to re-find in the grid.
    let hue = utils::stable_hash(node_name) as f32 / u64::MAX as f32;
    let color = egui::Color32::from(egui::ecolor::Hsva::new(hue, 0.5, 0.35, 1.0));
    ui.painter().rect_filled(thumbnail, 4.0, color);
    let text_position = egui::pos2(
        rect.center().x - galley.size().x / 2.0,
        thumbnail.bottom() + spacing,
    );
    ui.painter()
        .galley(text_position, galley, ui.visuals().text_color());
    response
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
    library: &SceneLibrary,
    accepts: impl Fn(&NodeDefinition) -> bool,
) -> Option<LibraryEntryId> {
    // Rendered once per frame. Finishing the loop (rather than returning early
    // on click) keeps the layout stable, matching the plan.
    let mut picked: Option<LibraryEntryId> = None;

    // TODO(Editor) a `Tab` should be an actual tab the user switches between,
    // not a heading in one long scroll - the menu is meant to be the UI view of
    // the nodes library, and is currently discarding the structure the library
    // hands it. See [[Nodes Menu, Categories]].
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_scroll")
        .show(ui, |ui| {
            for tab in library.tabs() {
                let categories: Vec<(&str, Vec<&LibraryEntry>)> = tab
                    .categories
                    .iter()
                    .map(|category| {
                        let nodes: Vec<&LibraryEntry> = category
                            .nodes
                            .iter()
                            .filter(|node| accepts(&node.definition))
                            .collect();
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
    scene_library: &SceneLibrary,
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
        if let Some(definition) = nodes_menu(ui, scene_library, |_| true) {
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
    let Some(NodesMenuRequest { context, scene, at }) = request.take() else {
        return;
    };
    let Some(definition) = picked else {
        return;
    };
    match context {
        NodesMenuContext::Place => commands.push(commands::graph::AddNode {
            definition,
            scene,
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
