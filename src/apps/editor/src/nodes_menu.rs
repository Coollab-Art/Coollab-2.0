use crate::command::commands::{Placing, SceneToRun};
use crate::command::{CommandQueue, commands};
use crate::document::{Document, EntryInProject, PlacingRule, SceneId, UiNodeKind};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use compiler::particles::ReflectedRule;
use coollab_formats::{AuthoredSceneKind, OwnUiNodeEntry, RuleId, own_ui_node_entries};
use coollab_scenes::{CopySource, LibraryEntry, SceneLibrary};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::sync::{Arc, Mutex};
use strum::IntoEnumIterator;

/// The two places the menu's scenes come from.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Source {
    /// What can be brought into the project: ours and the user's.
    #[default]
    Library,
    /// The project's own graphs, and what the user brought in.
    Project,
    /// What a graph holds of its own: its values, inputs and outputs.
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
/// picks at the top, to place in the authored scene `into`: only what a
/// scene of its kind may hold - particle rules only in a particle scene.
/// Returns the entry the user picked, if any.
fn nodes_menu(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    document: &Document,
    into: SceneId,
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
    let kind = (document.scene(into))
        .and_then(EntryInProject::authored_kind)
        .unwrap_or(AuthoredSceneKind::Graph);
    match source {
        Source::Library => library_menu(ui, library, document, into, kind),
        Source::Project => project_menu(ui, document, into, kind),
        Source::Graph => graph_menu(ui, kind),
    }
}

/// On hover of a rule's tile, its doc block (`doc`), rendered as markdown,
/// and what placing it in the particle scene `into` would turn off or write
/// over - never greyed out, as the most recent change wins. `rule` is told
/// from `version`, its entry's, which keys its doc, read once, and what is
/// worked out once per change of `into`.
fn show_rule_hover(
    response: egui::Response,
    document: &Document,
    into: SceneId,
    (rule, version): (&Arc<ReflectedRule>, u64),
    doc: impl FnOnce() -> Option<String>,
) {
    response.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        let doc_id = egui::Id::new(("nodes_menu_rule_doc_text", version));
        let doc = match ui.data(|data| data.get_temp::<Option<String>>(doc_id)) {
            Some(doc) => doc,
            None => {
                let doc = doc();
                ui.data_mut(|data| data.insert_temp(doc_id, doc.clone()));
                doc
            }
        };
        if let Some(doc) = &doc {
            let cache_id = egui::Id::new("nodes_menu_rule_doc");
            let cache = ui.data_mut(|data| {
                data.get_temp_mut_or_insert_with(cache_id, || {
                    Arc::new(Mutex::new(CommonMarkCache::default()))
                })
                .clone()
            });
            CommonMarkViewer::new().show(ui, &mut utils::lock(&cache), doc);
        }
        let key = (version, document.compiled_scene_key(into).ok());
        let placing_id = egui::Id::new(("nodes_menu_rule_placing", version));
        let cached: Option<(PlacingKey, PlacingRule)> = ui.data(|data| data.get_temp(placing_id));
        let placing = match cached {
            Some((cached_key, placing)) if cached_key == key => placing,
            _ => {
                // Nothing to say when the scene does not project, which its
                // compile reports.
                let placing = document.placing_rule(into, rule).unwrap_or_default();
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

/// The UiNodes a scene of `kind` holds of its own, by what they are: its
/// values, its inputs, its outputs, its population. Buttons rather than
/// tiles: there are many, and none has a picture to show.
fn graph_menu(ui: &mut egui::Ui, kind: AuthoredSceneKind) -> Option<Placing> {
    let entries =
        || (own_ui_node_entries().iter()).filter(move |entry| entry.kind.may_be_placed_in(kind));
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_graph_scroll")
        .show(ui, |ui| {
            for section in OwnSection::iter() {
                let in_section =
                    |entry: &&OwnUiNodeEntry| OwnSection::of(&entry.kind) == Some(section);
                if !entries().any(|entry| in_section(&entry)) {
                    continue;
                }
                ui.heading(section.heading());
                ui.horizontal_wrapped(|ui| {
                    let under = entries().filter(in_section);
                    for entry in under {
                        if ui.button(&entry.name).clicked() && picked.is_none() {
                            picked = Some(Placing::OwnUiNode(entry.id.clone()));
                        }
                    }
                });
            }
        });
    picked
}

/// A section of the Graph tab.
#[derive(Clone, Copy, PartialEq, strum::EnumIter)]
enum OwnSection {
    Values,
    Inputs,
    Outputs,
    Particles,
}

impl OwnSection {
    fn heading(self) -> &'static str {
        match self {
            OwnSection::Values => "Values",
            OwnSection::Inputs => "Inputs",
            OwnSection::Outputs => "Outputs",
            OwnSection::Particles => "Particles",
        }
    }

    /// The section listing a UiNode of `kind`; `None` for one placing a
    /// scene or a rule.
    fn of(kind: &UiNodeKind) -> Option<Self> {
        match kind {
            UiNodeKind::Value(_) => Some(OwnSection::Values),
            UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_) => Some(OwnSection::Inputs),
            UiNodeKind::Output(_) => Some(OwnSection::Outputs),
            UiNodeKind::Population(_) | UiNodeKind::TableSpawner(_) => Some(OwnSection::Particles),
            UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => None,
        }
    }
}

/// The project's authored scenes that may be placed in the scene `into`,
/// of `kind`, then the entries the user brought into the project - its
/// particle rules only in a particle scene.
fn project_menu(
    ui: &mut egui::Ui,
    document: &Document,
    into: SceneId,
    kind: AuthoredSceneKind,
) -> Option<Placing> {
    let offered =
        |id: SceneId| (document.kind_placing(id)).is_ok_and(|placed| placed.may_be_placed_in(kind));
    let graphs: Vec<(&str, Placing)> = document
        .authored_scenes_placeable_in(into)
        .into_iter()
        .filter(|(id, _)| offered(*id))
        .map(|(id, scene)| (scene.name(), Placing::Scene(SceneToRun::Scene(id))))
        .collect();
    let imported: Vec<(&str, Placing)> = document
        .imported_scenes()
        .into_iter()
        .filter(|(id, _)| offered(*id))
        .map(|(id, scene)| (scene.name(), Placing::Scene(SceneToRun::Scene(id))))
        .collect();
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_project_scroll")
        .show(ui, |ui| {
            let mut picked = None;
            if !graphs.is_empty() {
                ui.heading("Scenes");
                (picked, _) = node_grid(ui, egui::Id::new("nodes_menu_project_graphs"), graphs);
                ui.heading("Imported");
            }
            if imported.is_empty() {
                ui.weak(
                    "Nothing imported yet: File > Import files..., or drop files on the canvas.",
                );
                return picked;
            }
            let (clicked, hovered) =
                node_grid(ui, egui::Id::new("nodes_menu_project_grid"), imported);
            if let Some((Placing::Scene(SceneToRun::Scene(id)), response)) = hovered
                && let Some(copy) = document.scene(id)
                && let Some(CopySource::ParticleRule(text)) = copy.copy_source()
                && let Some(Ok(rule)) = (document.entries().rules.get(&RuleId::of_entry(id)))
                    .map(|rule| rule.reflected.as_ref())
            {
                // Changes with the document: worked out again only then.
                let version = egui::Id::new((id, document.revision())).value();
                let doc = || text.doc().ok().flatten().map(str::to_owned);
                show_rule_hover(response, document, into, (rule, version), doc);
            }
            picked.or(clicked)
        })
        .inner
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

/// The library's entries a scene of `kind` may hold: its particle rules
/// only in a particle scene. An entry the project holds no copy of yet has
/// no id to place a UiNode by: what it would be placed as answers instead
/// (`EntryKind::may_be_placed_in`, which `UiNodeKind::may_be_placed_in`
/// answers for it).
fn library_menu(
    ui: &mut egui::Ui,
    library: &SceneLibrary,
    document: &Document,
    into: SceneId,
    kind: AuthoredSceneKind,
) -> Option<Placing> {
    let offered = |entry: &&LibraryEntry| entry.source().entry_kind().may_be_placed_in(kind);
    let mut picked: Option<Placing> = None;

    // TODO(Editor) a `Tab` should be an actual tab the user switches between,
    // not a heading in one long scroll - the menu is meant to be the UI view of
    // the scene library, and is currently discarding the structure the library
    // hands it. See `Nodes Menu, Categories.md`.
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_scroll")
        .show(ui, |ui| {
            for tab in library.tabs() {
                let categories = || {
                    (tab.categories.iter())
                        .filter(|category| category.entries.iter().any(|entry| offered(&entry)))
                };
                if categories().next().is_none() {
                    continue; // A heading over nothing reads as a broken menu.
                }
                ui.heading(&tab.name);
                for category in categories() {
                    let category_name = category.name.as_str();
                    ui.colored_label(egui::Color32::RED, category_name);
                    let nodes = (category.entries.iter())
                        .filter(offered)
                        .map(|node| (node.id.display_name(), Placing::from(node.id.clone())));
                    let id = egui::Id::new(("nodes_menu_grid", &tab.name, category_name));
                    let (clicked, hovered) = node_grid(ui, id, nodes);
                    if picked.is_none() {
                        picked = clicked;
                    }
                    if let Some((Placing::Scene(SceneToRun::Library(entry)), response)) = hovered
                        && let Some(entry) = library.find(&entry)
                        && let Some(rule) = entry.rule()
                    {
                        let doc = || match entry.source() {
                            CopySource::ParticleRule(text) => {
                                text.doc().ok().flatten().map(str::to_owned)
                            }
                            CopySource::Scene(_) => None,
                        };
                        let rule = (rule, entry.version_hash());
                        show_rule_hover(response, document, into, rule, doc);
                    }
                }
            }
        });

    picked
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

    let Some(into) = request.as_ref().map(|request| request.scene) else {
        return;
    };
    let mut picked = None;
    let response = egui::Modal::new(egui::Id::new("nodes_menu_modal")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        if let Some(placing) = nodes_menu(ui, scene_library, document, into) {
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
            commands.push(commands::graph::AddNodeCompletingWire {
                placing,
                pos: at,
                dangling,
            })
        }
        NodesMenuContext::InsertIntoWire(wire) => {
            commands.push(commands::graph::InsertNodeIntoWire {
                placing,
                wire,
                center: at,
            })
        }
    }
}
