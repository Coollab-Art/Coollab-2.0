//! The nodes menu: every entry a UiNode can be placed from (`placeable`), by
//! main tab, secondary tab and group box, or ranked by a search. Picking one
//! issues the command the menu was opened for; the menu itself changes
//! nothing. See `Nodes Menu, Categories.md` and `291-Nodes Menu.md`.

mod masonry;
mod search;
mod tile;

use crate::command::commands::{Placing, SceneToRun};
use crate::command::{CommandQueue, commands};
use crate::document::{Document, EntryInProject, PlacingRule, SceneId};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use crate::placeable::{self, Fits};
use crate::widgets::{TabsDirection, cached, tabs, text_field};
use compiler::particles::ReflectedRule;
use coollab_formats::{AuthoredSceneKind, RuleId, UiNodeKind, intrinsic_ui_node_entry};
use coollab_scenes::{
    EntrySpot, GroupBox, MainTab, ParticleBox, SceneLibrary, SecondaryTab, main_tab_of,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_phosphor::regular as icons;
use masonry::masonry;
use scene_format::EntryMetadata;
use slots::{Interface, SlotId, SlotType};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use strum::IntoEnumIterator;
use tile::{TILE_HEIGHT, TILE_WIDTH, Tile};
use utils::Result;

/// How much of the screen the menu covers.
const SCREEN_FRACTION: f32 = 0.95;
/// The tiles across a group box: every box is as wide.
const TILES_ACROSS: usize = 3;
const BOX_GAP: f32 = 12.0;
const BOX_HEADER_HEIGHT: f32 = 26.0;
/// The button expanding or collapsing a box below its tiles.
const BOX_FOOTER_HEIGHT: f32 = 22.0;
/// How many rows a collapsed box holding more shows: one, and the top half
/// of the next, faded out, so more is visibly there.
const COLLAPSED_ROWS: f32 = 1.5;
const MAIN_TABS_WIDTH: f32 = 140.0;

/// An entry as the menu shows it, owned so the menu keeps it between
/// frames.
#[derive(Clone)]
struct MenuEntry {
    placing: Placing,
    name: String,
    metadata: EntryMetadata,
    spots: Vec<EntrySpot>,
    /// The pins a wire goes through, or why it doesn't fit what the menu was
    /// opened for.
    fit: Result<Fits>,
    /// The project holds it as its own: its tile carries a badge.
    belongs_to_project: bool,
    has_file: bool,
    /// What a search finds it by ([`search::search_keys`]).
    search_keys: Vec<(String, f64)>,
    /// The label of each input it has, for its pin buttons.
    input_labels: BTreeMap<SlotId, String>,
    /// For a UiNode intrinsic to the scene, its row of the Inputs & Outputs
    /// grid and the type of its pin, which gives its column.
    intrinsic: Option<(IntrinsicRow, SlotType)>,
}

/// A row of the Inputs & Outputs grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, strum::EnumIter)]
enum IntrinsicRow {
    Inputs,
    InheritedInputs,
    Outputs,
    Values,
}

impl IntrinsicRow {
    fn label(self) -> &'static str {
        match self {
            IntrinsicRow::Inputs => "Inputs",
            IntrinsicRow::InheritedInputs => "Inherited inputs",
            IntrinsicRow::Outputs => "Outputs",
            IntrinsicRow::Values => "Values",
        }
    }

    /// The row of a UiNode of `kind`; `None` for one listed elsewhere.
    fn of(kind: &UiNodeKind) -> Option<Self> {
        match kind {
            UiNodeKind::Input(_) => Some(IntrinsicRow::Inputs),
            UiNodeKind::InheritedInput(_) => Some(IntrinsicRow::InheritedInputs),
            UiNodeKind::Output(_) => Some(IntrinsicRow::Outputs),
            UiNodeKind::Value(_) => Some(IntrinsicRow::Values),
            UiNodeKind::TableOfParticles(_) | UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => None,
        }
    }
}

impl MenuEntry {
    fn fits(&self) -> bool {
        self.fit.is_ok()
    }

    /// The inputs a dragged wire may go into, when there are several.
    fn pin_choices(&self) -> Vec<(SlotId, String)> {
        let Ok(fits) = &self.fit else {
            return Vec::new();
        };
        match fits.inputs.len() > 1 {
            true => (fits.inputs.iter())
                .map(|input| {
                    let label = self.input_labels.get(input).cloned();
                    (input.clone(), label.unwrap_or_else(|| input.to_string()))
                })
                .collect(),
            false => Vec::new(),
        }
    }
}

/// What the menu's entries were worked out for.
#[derive(Clone, PartialEq)]
struct EntriesKey {
    document: u64,
    library: u64,
    into: SceneId,
    context: NodesMenuContext,
}

/// What the menu remembers for the session, in egui's memory.
#[derive(Clone, Default)]
struct MenuMemory {
    /// What the menu was last opened for: opening it anew clears the search.
    opened_for: Option<(SceneId, egui::Pos2)>,
    query: String,
    /// The fitting search result Enter places.
    selected: usize,
    /// The query `selected` was picked among: typing more selects the top
    /// result again.
    selected_for: String,
    /// `None` for a scene no user authors.
    main_tab_by_scene_kind: HashMap<Option<AuthoredSceneKind>, MainTab>,
    secondary_tab_by_main_tab: BTreeMap<MainTab, SecondaryTab>,
    expanded: BTreeSet<(MainTab, Option<SecondaryTab>, GroupBox)>,
}

/// What the user did in the menu.
enum MenuAction {
    Place {
        placing: Placing,
        input: Option<SlotId>,
    },
    Reveal(Placing),
}

/// The nodes menu, centred on screen and covering most of it. A `Modal`: it
/// dims the backdrop and handles Escape and click-outside itself.
pub fn show_nodes_menu_modal(
    ctx: &egui::Context,
    scene_library: &SceneLibrary,
    document: &Document,
    request: &mut Option<NodesMenuRequest>,
    commands: &mut CommandQueue,
) {
    let Some(NodesMenuRequest { context, scene, at }) = request.as_ref().copied() else {
        return;
    };
    let entries = cached_entries(ctx, document, scene_library, scene, context);
    let memory_id = egui::Id::new("nodes_menu_memory");
    let mut memory: MenuMemory = ctx
        .data(|data| data.get_temp(memory_id))
        .unwrap_or_default();
    let just_opened = memory.opened_for != Some((scene, at));
    if just_opened {
        memory.opened_for = Some((scene, at));
        memory.query.clear();
        memory.selected = 0;
    }
    let scene_kind = document
        .scene(scene)
        .and_then(EntryInProject::authored_kind);
    let size = ctx.content_rect().size() * SCREEN_FRACTION;
    let mut action = None;
    let response = egui::Modal::new(egui::Id::new("nodes_menu_modal")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        let search = text_field(
            ui,
            egui::TextEdit::singleline(&mut memory.query).desired_width(f32::INFINITY),
            "Search",
        );
        if just_opened {
            search.request_focus();
        }
        ui.add_space(6.0);
        let view = MenuView {
            document,
            library: scene_library,
            into: scene,
        };
        action = match memory.query.trim().is_empty() {
            true => view.browse(ui, &entries, &mut memory, scene_kind),
            false => search::show_search_results(ui, &view, &entries, &mut memory),
        };
    });
    // The back button is where a mouse says "dismiss", and egui's Modal only
    // knows about Escape and clicking outside.
    let dismissed = ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Extra1));
    let closing = action.is_some() || response.should_close() || dismissed;
    if closing {
        memory.opened_for = None;
    }
    ctx.data_mut(|data| data.insert_temp(memory_id, memory));
    if !closing {
        return;
    }
    *request = None;
    match action {
        Some(MenuAction::Place { placing, input }) => {
            push_placing(commands, context, scene, at, placing, input);
        }
        Some(MenuAction::Reveal(placing)) => {
            commands.push(commands::nodes_menu::RevealEntryFile { placing });
        }
        None => {}
    }
}

/// The command placing `placing` for what the menu was opened for.
fn push_placing(
    commands: &mut CommandQueue,
    context: NodesMenuContext,
    scene: SceneId,
    at: egui::Pos2,
    placing: Placing,
    input: Option<SlotId>,
) {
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
                input,
            })
        }
        NodesMenuContext::InsertIntoWire(wire) => {
            commands.push(commands::graph::InsertNodeIntoWire {
                placing,
                wire,
                center: at,
                input,
            })
        }
    }
}

/// The menu's entries, worked out again only when the document, the
/// library, the scene or what the menu was opened for changed - never per
/// frame.
fn cached_entries(
    ctx: &egui::Context,
    document: &Document,
    library: &SceneLibrary,
    into: SceneId,
    context: NodesMenuContext,
) -> Arc<Vec<MenuEntry>> {
    let key = EntriesKey {
        document: document.revision(),
        library: library.revision(),
        into,
        context,
    };
    cached(ctx, egui::Id::new("nodes_menu_entries"), key, || {
        Arc::new(menu_entries(document, library, into, context))
    })
}

fn menu_entries(
    document: &Document,
    library: &SceneLibrary,
    into: SceneId,
    context: NodesMenuContext,
) -> Vec<MenuEntry> {
    placeable::entries(document, library, into)
        .into_iter()
        .map(|entry| MenuEntry {
            fit: entry.fit(document, context),
            belongs_to_project: entry.belongs_to_project(),
            has_file: placeable::file_of(document, library, &entry.placing).is_some(),
            search_keys: search::search_keys(entry.name, entry.metadata, &entry.spots),
            input_labels: (entry.interface.iter())
                .flat_map(|interface| interface.inputs.iter())
                .map(|input| (input.contract.id.clone(), input.label().to_owned()))
                .collect(),
            intrinsic: intrinsic_grid_cell(&entry.placing, entry.interface.as_deref()),
            name: entry.name.to_owned(),
            metadata: entry.metadata.clone(),
            spots: entry.spots.into_owned(),
            placing: entry.placing,
        })
        .collect()
}

/// The row and the column of the Inputs & Outputs grid listing `placing`,
/// a UiNode intrinsic to the scene, of `interface`.
fn intrinsic_grid_cell(
    placing: &Placing,
    interface: Option<&Interface>,
) -> Option<(IntrinsicRow, SlotType)> {
    let Placing::Intrinsic(id) = placing else {
        return None;
    };
    let row = IntrinsicRow::of(&intrinsic_ui_node_entry(id)?.kind)?;
    let interface = interface?;
    let pin_type = (interface.outputs.first())
        .map(|output| output.contract.slot_type())
        .or_else(|| {
            interface
                .inputs
                .first()
                .map(|input| input.contract.slot_type())
        })?;
    Some((row, pin_type))
}

/// What the menu's views read.
struct MenuView<'a> {
    document: &'a Document,
    library: &'a SceneLibrary,
    into: SceneId,
}

impl MenuView<'_> {
    /// The tabs on the left, and the one picked laid out its own way: what
    /// fits what the menu was opened for only.
    fn browse(
        &self,
        ui: &mut egui::Ui,
        entries: &[MenuEntry],
        memory: &mut MenuMemory,
        scene_kind: Option<AuthoredSceneKind>,
    ) -> Option<MenuAction> {
        let fitting: Vec<&MenuEntry> = entries.iter().filter(|entry| entry.fits()).collect();
        let main_tabs: Vec<MainTab> = (MainTab::iter())
            .filter(|tab| in_tab(&fitting, *tab).next().is_some())
            .collect();
        let Some(&first) = main_tabs.first() else {
            ui.weak("Nothing fits here.");
            return None;
        };
        let is_particles = scene_kind == Some(AuthoredSceneKind::Particles);
        let default = match is_particles && main_tabs.contains(&MainTab::Particles) {
            true => MainTab::Particles,
            false => first,
        };
        let mut main_tab = (memory.main_tab_by_scene_kind.get(&scene_kind))
            .copied()
            .filter(|tab| main_tabs.contains(tab))
            .unwrap_or(default);
        let mut action = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(MAIN_TABS_WIDTH);
                let labelled: Vec<(MainTab, &str)> =
                    main_tabs.iter().map(|tab| (*tab, tab.label())).collect();
                tabs(ui, &mut main_tab, &labelled, TabsDirection::Vertical);
            });
            ui.separator();
            ui.vertical(|ui| {
                action = self.show_main_tab(ui, &fitting, main_tab, memory);
            });
        });
        memory.main_tab_by_scene_kind.insert(scene_kind, main_tab);
        action
    }

    /// The main tab `main_tab`: Images by secondary tab, then each tab its
    /// group boxes, or one flat grid.
    fn show_main_tab(
        &self,
        ui: &mut egui::Ui,
        fitting: &[&MenuEntry],
        main_tab: MainTab,
        memory: &mut MenuMemory,
    ) -> Option<MenuAction> {
        let secondary_tab = match main_tab {
            MainTab::Images => {
                let secondary_tabs: Vec<SecondaryTab> = (SecondaryTab::iter())
                    .filter(|secondary| {
                        (in_tab(fitting, main_tab))
                            .any(|(_, spot)| spot.secondary_tab == Some(*secondary))
                    })
                    .collect();
                let mut secondary = (memory.secondary_tab_by_main_tab.get(&main_tab))
                    .copied()
                    .filter(|secondary| secondary_tabs.contains(secondary))
                    .or_else(|| secondary_tabs.first().copied());
                if let Some(selected) = secondary.as_mut() {
                    let labelled: Vec<(SecondaryTab, &str)> = (secondary_tabs.iter())
                        .map(|tab| (*tab, tab.label()))
                        .collect();
                    tabs(ui, selected, &labelled, TabsDirection::Horizontal);
                    memory.secondary_tab_by_main_tab.insert(main_tab, *selected);
                }
                secondary
            }
            MainTab::Text
            | MainTab::Math
            | MainTab::Events
            | MainTab::Tables
            | MainTab::Particles
            | MainTab::InputsAndOutputs => None,
        };
        if main_tab == MainTab::InputsAndOutputs {
            return self.intrinsic_grid(ui, fitting);
        }
        let mut boxes: BTreeMap<Option<GroupBox>, Vec<&MenuEntry>> = BTreeMap::new();
        for (entry, spot) in in_tab(fitting, main_tab) {
            if spot.secondary_tab == secondary_tab {
                let listed = boxes.entry(spot.group_box.clone()).or_default();
                if !listed.iter().any(|known| known.placing == entry.placing) {
                    listed.push(entry);
                }
            }
        }
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt(("nodes_menu_tab", main_tab, secondary_tab))
            .show(ui, |ui| {
                action = self.group_boxes(ui, &boxes, main_tab, secondary_tab, memory);
            });
        action
    }

    /// The UiNodes intrinsic to the scene as a grid: a row per what they
    /// are, a column per type, by family; the row labels stay while the
    /// columns scroll.
    fn intrinsic_grid(&self, ui: &mut egui::Ui, fitting: &[&MenuEntry]) -> Option<MenuAction> {
        let placed: Vec<(&MenuEntry, IntrinsicRow, &SlotType)> = (fitting.iter())
            .filter_map(|entry| {
                let (row, pin_type) = entry.intrinsic.as_ref()?;
                Some((*entry, *row, pin_type))
            })
            .collect();
        let mut columns: Vec<&SlotType> = placed.iter().map(|(_, _, pin_type)| *pin_type).collect();
        columns.sort_by_key(|pin_type| (main_tab_of(pin_type), pin_type.to_string()));
        columns.dedup();
        let rows: Vec<IntrinsicRow> = (IntrinsicRow::iter())
            .filter(|row| placed.iter().any(|(_, placed_row, _)| placed_row == row))
            .collect();
        let row_height = TILE_HEIGHT + ui.spacing().item_spacing.y;
        let mut action = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.add_space(row_height / 3.0);
                for row in &rows {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(120.0, row_height), egui::Sense::hover());
                    ui.painter().text(
                        rect.left_center(),
                        egui::Align2::LEFT_CENTER,
                        row.label(),
                        egui::TextStyle::Body.resolve(ui.style()),
                        ui.visuals().strong_text_color(),
                    );
                }
            });
            egui::ScrollArea::horizontal()
                .id_salt("nodes_menu_intrinsic_grid")
                .show(ui, |ui| {
                    egui::Grid::new("nodes_menu_intrinsic_cells").show(ui, |ui| {
                        for pin_type in &columns {
                            ui.weak(pin_type.to_string());
                        }
                        ui.end_row();
                        for row in &rows {
                            for pin_type in &columns {
                                let cell = (placed.iter())
                                    .find(|(_, placed_row, placed_type)| {
                                        placed_row == row && placed_type == pin_type
                                    })
                                    .map(|(entry, _, _)| *entry);
                                match cell {
                                    Some(entry) => {
                                        let tile = Tile::show(ui, entry);
                                        self.show_hover(&tile.response, entry, None);
                                        if let Some(picked) = tile.action(entry) {
                                            action = Some(picked);
                                        }
                                    }
                                    None => {
                                        ui.allocate_exact_size(
                                            egui::vec2(TILE_WIDTH, TILE_HEIGHT),
                                            egui::Sense::hover(),
                                        );
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
        });
        action
    }

    /// `boxes` packed as a masonry: every box as wide, each in the shortest
    /// column. The box with no group box is the tab's one
    /// flat grid.
    fn group_boxes(
        &self,
        ui: &mut egui::Ui,
        boxes: &BTreeMap<Option<GroupBox>, Vec<&MenuEntry>>,
        main_tab: MainTab,
        secondary_tab: Option<SecondaryTab>,
        memory: &mut MenuMemory,
    ) -> Option<MenuAction> {
        let spacing = ui.spacing().item_spacing;
        let box_width = TILES_ACROSS as f32 * (TILE_WIDTH + spacing.x);
        let columns = ((ui.available_width() + BOX_GAP) / (box_width + BOX_GAP))
            .floor()
            .max(1.0) as usize;
        let row_height = TILE_HEIGHT + spacing.y;
        let layouts: Vec<BoxLayout> = (boxes.iter())
            .map(|(group_box, entries)| {
                let rows = entries.len().div_ceil(TILES_ACROSS).max(1);
                let expanded = match group_box {
                    Some(group_box) => {
                        (memory.expanded).contains(&(main_tab, secondary_tab, group_box.clone()))
                    }
                    // The flat grid shows every tile.
                    None => true,
                };
                BoxLayout::new(rows, expanded, group_box.is_some(), row_height)
            })
            .collect();
        let heights: Vec<f32> = layouts.iter().map(|layout| layout.height).collect();
        let (placed, total_height) = masonry(&heights, columns, BOX_GAP);
        let origin = ui.cursor().min;
        let (_, painted) = ui.allocate_space(egui::vec2(ui.available_width(), total_height));
        let mut action = None;
        for (((group_box, entries), layout), placed) in boxes.iter().zip(&layouts).zip(placed) {
            let min = origin + egui::vec2(placed.column as f32 * (box_width + BOX_GAP), placed.top);
            let rect = egui::Rect::from_min_size(min, egui::vec2(box_width, layout.height));
            let builder = egui::UiBuilder::new()
                .id_salt(("group_box", group_box))
                .max_rect(rect);
            let mut child = ui.new_child(builder);
            child.set_clip_rect(rect.intersect(painted.intersect(ui.clip_rect())));
            let shown = self.group_box(&mut child, group_box.as_ref(), entries, layout);
            match shown {
                BoxEvent::Toggle => {
                    if let Some(group_box) = group_box {
                        let key = (main_tab, secondary_tab, group_box.clone());
                        if !memory.expanded.remove(&key) {
                            memory.expanded.insert(key);
                        }
                    }
                }
                BoxEvent::Action(picked) => action = Some(picked),
                BoxEvent::Nothing => {}
            }
        }
        action
    }

    /// One group box: its header, its tiles - one row and a half, faded out,
    /// while collapsed - and the button expanding or collapsing it.
    fn group_box(
        &self,
        ui: &mut egui::Ui,
        group_box: Option<&GroupBox>,
        entries: &[&MenuEntry],
        layout: &BoxLayout,
    ) -> BoxEvent {
        let mut event = BoxEvent::Nothing;
        if let Some(group_box) = group_box {
            ui.horizontal(|ui| {
                ui.set_height(BOX_HEADER_HEIGHT);
                let title = match group_box_icon(group_box) {
                    Some(icon) => format!("{icon} {}", group_box.label()),
                    None => group_box.label().to_owned(),
                };
                ui.strong(title);
                if layout.can_expand {
                    let caret = match layout.expanded {
                        true => icons::CARET_DOWN,
                        false => icons::CARET_RIGHT,
                    };
                    if ui.small_button(caret).clicked() {
                        event = BoxEvent::Toggle;
                    }
                }
            });
        }
        let tiles_top = ui.cursor().min.y;
        egui::Grid::new(ui.id().with("tiles")).show(ui, |ui| {
            for (index, entry) in entries.iter().enumerate() {
                if index % TILES_ACROSS == 0 && index != 0 {
                    ui.end_row();
                }
                let tile = Tile::show(ui, entry);
                self.show_hover(&tile.response, entry, None);
                if let Some(picked) = tile.action(entry) {
                    event = BoxEvent::Action(picked);
                }
            }
        });
        if layout.can_expand && !layout.expanded {
            fade_out(ui, tiles_top + layout.tiles_height, layout.row_height / 2.0);
        }
        if layout.can_expand {
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                    egui::pos2(ui.min_rect().left(), tiles_top + layout.tiles_height),
                    egui::vec2(ui.available_width(), BOX_FOOTER_HEIGHT),
                )),
                |ui| {
                    let label = match layout.expanded {
                        true => "Show less".to_owned(),
                        false => format!("Show all {}", entries.len()),
                    };
                    if ui.small_button(label).clicked() {
                        event = BoxEvent::Toggle;
                    }
                },
            );
        }
        event
    }

    /// On hover of `entry`'s tile: its description, rendered as markdown,
    /// its other places in the menu (`other_paths`), and for a particle rule
    /// what placing it would turn off or write over.
    fn show_hover(
        &self,
        response: &egui::Response,
        entry: &MenuEntry,
        other_paths: Option<&[String]>,
    ) {
        let rule = rule_of(self.library, self.document, &entry.placing);
        let has_something = entry.metadata.description.is_some()
            || other_paths.is_some_and(|paths| !paths.is_empty())
            || rule.is_some()
            || entry.fit.is_err();
        if !has_something {
            return;
        }
        response.clone().on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            if let Err(error) = &entry.fit {
                ui.colored_label(ui.visuals().warn_fg_color, error.to_string());
            }
            if let Some(description) = &entry.metadata.description {
                let cache_id = egui::Id::new("nodes_menu_description");
                let cache = ui.data_mut(|data| {
                    data.get_temp_mut_or_insert_with(cache_id, || {
                        Arc::new(Mutex::new(CommonMarkCache::default()))
                    })
                    .clone()
                });
                CommonMarkViewer::new().show(ui, &mut utils::lock(&cache), description);
            }
            if let Some(paths) = other_paths.filter(|paths| !paths.is_empty()) {
                ui.weak(format!("Also in: {}", paths.join(", ")));
            }
            if let Some(rule) = rule {
                rule_placing_notes(ui, self.document, self.into, rule);
            }
        });
    }
}

/// How a group box lays out: worked out from its tile count before it is
/// drawn, which the masonry places it by.
struct BoxLayout {
    expanded: bool,
    /// It holds more than one row, so it collapses to a row and a half.
    can_expand: bool,
    row_height: f32,
    tiles_height: f32,
    height: f32,
}

impl BoxLayout {
    fn new(rows: usize, expanded: bool, has_header: bool, row_height: f32) -> Self {
        let can_expand = has_header && rows > 1;
        let rows_shown = match can_expand && !expanded {
            true => COLLAPSED_ROWS,
            false => rows as f32,
        };
        let tiles_height = rows_shown * row_height;
        let header = if has_header { BOX_HEADER_HEIGHT } else { 0.0 };
        let footer = if can_expand { BOX_FOOTER_HEIGHT } else { 0.0 };
        Self {
            expanded,
            can_expand,
            row_height,
            tiles_height,
            height: header + tiles_height + footer,
        }
    }
}

enum BoxEvent {
    Nothing,
    Toggle,
    Action(MenuAction),
}

/// The fitting entries listed in `main_tab`, with each of their spots there.
fn in_tab<'a>(
    entries: &'a [&'a MenuEntry],
    main_tab: MainTab,
) -> impl Iterator<Item = (&'a MenuEntry, &'a EntrySpot)> + 'a {
    (entries.iter()).flat_map(move |entry| {
        (entry.spots.iter())
            .filter(move |spot| spot.main_tab == main_tab)
            .map(move |spot| (*entry, spot))
    })
}

/// The icon a group box's header shows: a particle box's.
fn group_box_icon(group_box: &GroupBox) -> Option<&'static str> {
    let GroupBox::Particles(particle_box) = group_box else {
        return None;
    };
    Some(match particle_box {
        ParticleBox::Spawn => icons::SPARKLE,
        ParticleBox::Motion => icons::ARROWS_OUT_CARDINAL,
        ParticleBox::Renderers => icons::PAINT_BRUSH,
        ParticleBox::Color => icons::PALETTE,
        ParticleBox::Size => icons::ARROWS_OUT,
        ParticleBox::Rotation => icons::ARROW_CLOCKWISE,
        ParticleBox::Lifetime => icons::HOURGLASS,
        ParticleBox::Custom(_) => icons::TAG,
        ParticleBox::PartialSystems => icons::TREE_STRUCTURE,
    })
}

/// Fades what is drawn from `top` down `height` into the panel's colour,
/// across the whole width: more tiles are visibly there.
fn fade_out(ui: &egui::Ui, top: f32, height: f32) {
    let rect = egui::Rect::from_min_max(
        egui::pos2(ui.min_rect().left(), top - height),
        egui::pos2(ui.max_rect().right(), top),
    );
    let fill = ui.visuals().panel_fill;
    let mut mesh = egui::Mesh::default();
    let clear = fill.gamma_multiply(0.0);
    mesh.colored_vertex(rect.left_top(), clear);
    mesh.colored_vertex(rect.right_top(), clear);
    mesh.colored_vertex(rect.right_bottom(), fill);
    mesh.colored_vertex(rect.left_bottom(), fill);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}

/// The rule `placing` places, reflected, and a key changing whenever it
/// may have, which only keys the cache of what is worked out of it; `None`
/// for anything else.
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

/// What placing `rule` in the particle scene `into` would turn off or
/// override: a warning only, since the most recent change wins. Worked out
/// once per `rule_key` and compile of `into`.
fn rule_placing_notes(
    ui: &mut egui::Ui,
    document: &Document,
    into: SceneId,
    (rule, rule_key): (Arc<ReflectedRule>, u64),
) {
    let key = (rule_key, document.compiled_scene_key(into).ok());
    let id = egui::Id::new(("nodes_menu_rule_placing", rule_key));
    // Nothing to say when the scene does not project, which its compile
    // reports.
    let placing: PlacingRule = cached(ui.ctx(), id, key, || {
        document.placing_rule(into, &rule).unwrap_or_default()
    });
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
}
