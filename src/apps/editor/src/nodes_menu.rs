use crate::command::commands::{Placing, SceneToRun};
use crate::command::{CommandQueue, commands};
use crate::document::{Document, PlacingRule, SceneId};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use crate::placeable::{self, PlaceableEntry};
use compiler::particles::ReflectedRule;
use coollab_formats::RuleId;
use coollab_scenes::{GroupBox, SceneLibrary};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::sync::{Arc, Mutex};

/// Where the menu's entries come from.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Source {
    /// What can be brought into the project: ours and the user's.
    #[default]
    Library,
    /// The project's own graphs, and what the user brought in.
    Project,
    /// What a scene holds of its own: its values, inputs and outputs, a
    /// particle scene's Tables of particles.
    Graph,
}

/// One scene of the menu: its thumbnail over its name, clickable as a whole.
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
    // Placeholder until scenes carry real thumbnails (see `Roadmap Dev.md`,
    // "Generate node thumbnails"). The hue is derived from the name so a scene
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

/// The grid of every entry, from the library or the project, as the user
/// picks at the top, to place in the authored scene `into`: only what it may
/// hold - particle rules only in a particle scene. Returns the entry the user
/// picked, if any.
fn nodes_menu(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    document: &Document,
    into: SceneId,
    context: NodesMenuContext,
) -> Option<Placing> {
    // The menu's choice, kept while it is closed.
    let source_id = ui.id().with("nodes_menu_source");
    let mut source: Source = ui.data(|data| data.get_temp(source_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.selectable_value(&mut source, Source::Library, "Library");
        ui.selectable_value(&mut source, Source::Project, "Project");
        ui.selectable_value(&mut source, Source::Graph, "Graph");
    });
    ui.data_mut(|data| data.insert_temp(source_id, source));
    ui.separator();
    // TODO(Editor) one flat grid per source until the menu lays the entries
    // out in tabs and group boxes, by their spots. See `Nodes Menu,
    // Categories.md`.
    let entries = placeable::entries(document, library, into);
    let offered: Vec<&PlaceableEntry> = (entries.iter())
        .filter(|entry| match source {
            Source::Library => matches!(entry.placing, Placing::Scene(SceneToRun::Library(_))),
            Source::Project => entry.is_the_project_s(),
            Source::Graph => matches!(entry.placing, Placing::Intrinsic(_)),
        })
        .filter(|entry| entry.fit(document, context).is_ok())
        .collect();
    match source {
        Source::Library | Source::Project => {
            entries_grid(ui, library, document, into, &offered, source)
        }
        Source::Graph => graph_menu(ui, &offered),
    }
}

/// `offered` as a grid of tiles, a rule's hovered with what placing it does.
fn entries_grid(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    document: &Document,
    into: SceneId,
    offered: &[&PlaceableEntry],
    source: Source,
) -> Option<Placing> {
    if offered.is_empty() && source == Source::Project {
        ui.weak("Nothing in the project yet: File > Import files..., or drop files on the canvas.");
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_scroll")
        .show(ui, |ui| {
            let tiles = (offered.iter()).map(|entry| (entry.name, entry.placing.clone()));
            let (clicked, hovered) = node_grid(ui, egui::Id::new("nodes_menu_grid"), tiles);
            if let Some((placing, response)) = hovered
                && let Some(entry) = offered.iter().find(|entry| entry.placing == placing)
                && let Some(rule) = rule_of(library, document, &placing)
            {
                let description = entry.metadata.description.as_deref();
                show_rule_hover(response, document, into, rule, description);
            }
            clicked
        })
        .inner
}

/// The rule `placing` places, reflected, and the version that keys what is
/// worked out of it; `None` for anything else.
fn rule_of(
    library: &SceneLibrary,
    document: &Document,
    placing: &Placing,
) -> Option<(Arc<ReflectedRule>, u64)> {
    match placing {
        Placing::Scene(SceneToRun::Library(id)) => {
            let entry = library.find(id)?;
            Some((entry.rule()?.clone(), entry.version_hash()))
        }
        Placing::Scene(SceneToRun::Scene(id)) => {
            let rule = document.entries().rules.get(&RuleId::of_entry(*id))?;
            let reflected = rule.reflected.as_ref().ok()?.clone();
            // Changes with the document: worked out again only then.
            Some((reflected, egui::Id::new((id, document.revision())).value()))
        }
        Placing::Intrinsic(_) => None,
    }
}

/// On hover of a rule's tile, its description, rendered as markdown, and
/// what placing it in the particle scene `into` would turn off or write
/// over, never greyed out, as the most recent change wins. `rule` is told
/// from `version`, its entry's, which keys what is worked out once per
/// change of `into`.
fn show_rule_hover(
    response: egui::Response,
    document: &Document,
    into: SceneId,
    (rule, version): (Arc<ReflectedRule>, u64),
    description: Option<&str>,
) {
    response.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        if let Some(description) = description {
            let cache_id = egui::Id::new("nodes_menu_rule_doc");
            let cache = ui.data_mut(|data| {
                data.get_temp_mut_or_insert_with(cache_id, || {
                    Arc::new(Mutex::new(CommonMarkCache::default()))
                })
                .clone()
            });
            CommonMarkViewer::new().show(ui, &mut utils::lock(&cache), description);
        }
        let key = (version, document.compiled_scene_key(into).ok());
        let placing_id = egui::Id::new(("nodes_menu_rule_placing", version));
        let cached: Option<(PlacingKey, PlacingRule)> = ui.data(|data| data.get_temp(placing_id));
        let placing = match cached {
            Some((cached_key, placing)) if cached_key == key => placing,
            _ => {
                // Nothing to say when the scene does not project, which its
                // compile reports.
                let placing = document.placing_rule(into, &rule).unwrap_or_default();
                ui.data_mut(|data| data.insert_temp(placing_id, (key, placing.clone())));
                placing
            }
        };
        if !placing.turns_off.is_empty() || !placing.overrides.is_empty() {
            ui.separator();
        }
        if !placing.turns_off.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Placing it turns off: {}", placing.turns_off.join(", ")),
            );
        }
        if !placing.overrides.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("It overrides {}", placing.overrides.join(", ")),
            );
        }
    });
}

/// What a rule's hover was worked out against: its entry's version, and its
/// scene's compile key.
type PlacingKey = (u64, Option<u64>);

/// The UiNodes a scene holds of its own, by their group box - each has one
/// spot (`intrinsic_ui_node_spot`): its values, its inputs, its outputs, its
/// Tables of particles. Buttons rather than tiles: there are many, and none
/// has a picture to show.
fn graph_menu(ui: &mut egui::Ui, offered: &[&PlaceableEntry]) -> Option<Placing> {
    let group_box =
        |entry: &PlaceableEntry| (entry.spots.first()).and_then(|spot| spot.group_box.clone());
    let mut boxes: Vec<GroupBox> = offered
        .iter()
        .filter_map(|entry| group_box(entry))
        .collect();
    boxes.sort();
    boxes.dedup();
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_graph_scroll")
        .show(ui, |ui| {
            for shown in boxes {
                ui.heading(shown.label());
                ui.horizontal_wrapped(|ui| {
                    for entry in offered
                        .iter()
                        .filter(|entry| group_box(entry).as_ref() == Some(&shown))
                    {
                        if ui.button(entry.name).clicked() && picked.is_none() {
                            picked = Some(entry.placing.clone());
                        }
                    }
                });
            }
        });
    picked
}

/// `nodes` as a grid, three a row; the one clicked, if any, and the one
/// hovered, with its tile's response.
fn node_grid<'a>(
    ui: &mut egui::Ui,
    id: egui::Id,
    nodes: impl IntoIterator<Item = (&'a str, Placing)>,
) -> (Option<Placing>, Option<(Placing, egui::Response)>) {
    let mut picked = None;
    let mut hovered = None;
    egui::Grid::new(id).striped(false).show(ui, |ui| {
        for (i, (name, placing)) in nodes.into_iter().enumerate() {
            if i % 3 == 0 && i != 0 {
                ui.end_row();
            }
            // Laid out to the end even once one is clicked, so the layout
            // stays stable.
            let response = node_ui(ui, name);
            if response.clicked() && picked.is_none() {
                picked = Some(placing);
            } else if response.hovered() {
                hovered = Some((placing, response));
            }
        }
    });
    (picked, hovered)
}

/// The nodes menu, centred on screen and covering most of it - the shape
/// `Editor.md` asks for. A `Modal` rather than a popup: it dims the backdrop
/// and handles Escape and click-outside itself. Picking a scene issues the
/// command the menu was opened for; the menu itself changes nothing.
pub fn show_nodes_menu_modal(
    ctx: &egui::Context,
    scene_library: &SceneLibrary,
    document: &Document,
    request: &mut Option<NodesMenuRequest>,
    commands: &mut CommandQueue,
) {
    const SCREEN_FRACTION: f32 = 0.8;

    if request.is_none() {
        return;
    }
    let size = ctx.content_rect().size() * SCREEN_FRACTION;

    let Some((into, context)) = request
        .as_ref()
        .map(|request| (request.scene, request.context))
    else {
        return;
    };
    let mut picked = None;
    let response = egui::Modal::new(egui::Id::new("nodes_menu_modal")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        if let Some(placing) = nodes_menu(ui, scene_library, document, into, context) {
            picked = Some(placing);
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
    let Some(placing) = picked else {
        return;
    };
    match context {
        NodesMenuContext::Place => commands.push(commands::graph::AddNode {
            placing,
            scene,
            pos: at,
        }),
        NodesMenuContext::CompleteWire(dangling) => {
            // TODO(Nodes Menu) pin buttons when several inputs accept the
            // wire (a transition's From and To): the first is wired.
            commands.push(commands::graph::AddNodeCompletingWire {
                placing,
                pos: at,
                dangling,
                input: None,
            })
        }
        NodesMenuContext::InsertIntoWire(wire) => {
            commands.push(commands::graph::InsertNodeIntoWire {
                placing,
                wire,
                center: at,
                input: None,
            })
        }
    }
}
