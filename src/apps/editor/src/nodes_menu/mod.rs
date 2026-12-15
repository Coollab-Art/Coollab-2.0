//! The nodes menu: every entry a UiNode can be placed from (`placeable`),
//! plus one importing image files, listed by main tab, secondary tab and
//! group box, or ranked by a search. Picking an entry issues the command
//! placing it as the menu was opened for - the import's opens the file picker
//! first; the menu itself changes nothing. See `Nodes Menu, Categories.md`
//! and `291-Nodes Menu.md`.

mod masonry;
mod search;
mod tile;

pub(crate) use tile::paint_thumbnail;

use crate::attribute_icons::{CUSTOM_ATTRIBUTE_ICON, attribute_icon};
use crate::command::commands::project::FileFilter;
use crate::command::commands::scene::NewScene;
use crate::command::commands::{Placing, SceneToRun};
use crate::command::{CommandQueue, commands};
use crate::document::{
    AuthoredSceneSpec, AuthoredUiNode, Document, EntryInProject, PlacingRule, ProjectedNode,
    SceneId, imagined_node,
};
use crate::node_graph::{GraphContent, NodesMenuRequest, canvas_style};
use crate::placeable::{self, DanglingWire, Fits, PlaceableEntry, WireToFit};
use crate::theme::Theme;
use crate::type_look::Family;
use crate::widgets::{TabsDirection, cached, tabs, text_field};
use compiler::particles::{Dimension, RuleDeclaration};
use coollab_formats::{AuthoredSceneKind, intrinsic_ui_node_entry};
use coollab_scenes::{
    EntrySpot, Format, Group, GroupBox, IntrinsicRow, MainTab, ParticleBox, SceneLibrary,
    SecondaryTab, SpotPlace, TypeColumn, group_of, grouped_name, scene_spots,
};
use egui::{Color32, RichText};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_noodle::{CanvasStyle, Wire, show_node};
use egui_phosphor::regular as icons;
use masonry::masonry;
use scene_format::EntryMetadata;
use slots::{ElementRole, Interface, Package, SlotId};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use strum::IntoEnumIterator;
use tile::{TILE_HEIGHT, TILE_WIDTH};
use utils::{Error, Result};

/// How much of the screen the menu covers.
const SCREEN_FRACTION: f32 = 0.85;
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

/// After the name of an entry of the user's library that another entry's name collides with
/// (`311-Packages and Namesakes.md`).
const USERS_MARKER: &str = "(yours)";

/// What picking an entry does.
#[derive(Clone, PartialEq)]
enum Pick {
    /// Places a UiNode of it, as the menu was opened for.
    Place(Placing),
    /// Opens the file picker on files of a format, and places a UiNode of
    /// each imported.
    ImportFiles(Format),
    /// Nothing: a library file that never loaded, listed for why it does not.
    Nothing,
}

/// An entry as the menu shows it, owned so the menu keeps it between
/// frames.
#[derive(Clone)]
struct MenuEntry {
    pick: Pick,
    /// What a search lists it as: "Blend (Multiply)" for an implementation of a group
    /// (`coollab_scenes::grouped_name`).
    name: String,
    browsed: Browsed,
    /// Markdown.
    description: Option<String>,
    spots: Vec<EntrySpot>,
    /// The pins a wire goes through, or why it doesn't fit what the menu was
    /// opened for - or can't be placed at all, its file never having loaded.
    fit: Result<Fits>,
    /// Why its library file no longer loads: it places the last version that did.
    newer_file_error: Option<Error>,
    /// The project holds it as its own: its tile carries a badge.
    belongs_to_project: bool,
    has_file: bool,
    /// What a search finds it by ([`search::search_keys`]).
    search_keys: Vec<(String, f64)>,
    /// The label of each input it has, for its pin buttons.
    input_labels: BTreeMap<SlotId, String>,
    /// For a UiNode intrinsic to the scene, it as placed there, with what is derived of it: what
    /// the Inputs & Outputs grid draws.
    as_placed: Option<Arc<ProjectedNode>>,
}

/// What a [`MenuEntry`]'s tile reads while browsing.
#[derive(Clone, Copy)]
enum Browsed {
    AsItsName,
    /// Its group's label ("Blend"), for the implementation the group places before another is
    /// picked.
    As(&'static str),
    /// Not listed: an implementation of a group other than its default, which only a search lists.
    SearchOnly,
}

impl MenuEntry {
    fn fits(&self) -> bool {
        self.fit.is_ok()
    }

    /// What its tile reads ([`Browsed`]).
    fn tile_name(&self) -> &str {
        match self.browsed {
            Browsed::AsItsName | Browsed::SearchOnly => &self.name,
            Browsed::As(label) => label,
        }
    }

    /// The inputs a dragged wire may go into, when there are several.
    fn pin_choices(&self) -> Vec<(SlotId, String)> {
        let Ok(fits) = &self.fit else {
            return Vec::new();
        };
        if fits.inputs.len() > 1 {
            (fits.inputs.iter())
                .map(|input| {
                    let label = self.input_labels.get(input).cloned();
                    (input.clone(), label.unwrap_or_else(|| input.to_string()))
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// What picking it does, through `input` when one was chosen among
    /// [`Self::pin_choices`]; `None` when it does not fit.
    fn action(&self, input: Option<SlotId>) -> Option<MenuAction> {
        self.fit.as_ref().ok()?;
        match &self.pick {
            Pick::Place(placing) => Some(MenuAction::Place {
                placing: placing.clone(),
                input,
            }),
            Pick::ImportFiles(format) => Some(MenuAction::ImportFiles(*format)),
            Pick::Nothing => None,
        }
    }
}

/// What the menu's entries were worked out for.
#[derive(Clone, PartialEq)]
struct EntriesKey {
    document: u64,
    library: u64,
    into: SceneId,
    wire: Option<WireToFit>,
    /// Opened to fill a Switcher's cell: only the scenes giving an image.
    for_a_cell: bool,
}

/// What the menu remembers for the session, in egui's memory.
#[derive(Clone, Default)]
struct MenuMemory {
    /// What the menu was last opened for: opening it anew clears the search.
    opened_for: Option<NodesMenuRequest>,
    query: String,
    /// The fitting search result Enter places: the top one again as the
    /// query changes.
    selected: usize,
    /// The main tab shown, worked out when the menu opens, then the one
    /// clicked - a greyed one included. Never remembered across openings,
    /// nor are the secondary tabs: a menu opening where it was left last
    /// time surprises more than it helps.
    main_tab: Option<MainTab>,
    /// The secondary tab clicked in each main tab since the menu opened.
    secondary_tab_by_main_tab: BTreeMap<MainTab, SecondaryTab>,
    expanded: BTreeSet<(MainTab, Option<SecondaryTab>, GroupBox)>,
}

/// What the user did in the menu.
enum MenuAction {
    Place {
        placing: Placing,
        input: Option<SlotId>,
    },
    ImportFiles(Format),
    Reveal(Placing),
    CreateParticleScene(Dimension),
}

/// The nodes menu, centred on screen and covering most of it. A `Modal`: it
/// dims the backdrop and handles Escape and click-outside itself.
pub fn show_nodes_menu_modal(
    ctx: &egui::Context,
    scene_library: &SceneLibrary,
    document: &Document,
    request: &mut Option<NodesMenuRequest>,
    commands: &mut CommandQueue,
    theme: Theme,
) {
    let Some(opened_for) = *request else {
        return;
    };
    // The wire it was opened for went away, a peer deleting its UiNode.
    let Some(scene) = opened_for.scene(document) else {
        *request = None;
        return;
    };
    let wire = opened_for.wire();
    let for_a_cell = matches!(opened_for, NodesMenuRequest::Cell { .. });
    let entries_key = EntriesKey {
        document: document.revision(),
        library: scene_library.revision(),
        into: scene,
        wire,
        for_a_cell,
    };
    let entries = cached(
        ctx,
        egui::Id::unique("nodes_menu_entries"),
        entries_key.clone(),
        || {
            Arc::new(menu_entries(
                document,
                scene_library,
                scene,
                wire,
                for_a_cell,
            ))
        },
    );
    let memory_id = egui::Id::unique("nodes_menu_memory");
    let mut memory: MenuMemory = ctx
        .data(|data| data.get_temp(memory_id))
        .unwrap_or_default();
    let just_opened = memory.opened_for != Some(opened_for);
    if just_opened {
        memory.opened_for = Some(opened_for);
        memory.query.clear();
        memory.selected = 0;
        memory.main_tab = None;
        memory.secondary_tab_by_main_tab.clear();
    }
    let scene_kind = document
        .scene(scene)
        .and_then(EntryInProject::authored_kind);
    let size = ctx.content_rect().size() * SCREEN_FRACTION;
    let mut action = None;
    let response = egui::Modal::new(egui::Id::unique("nodes_menu_modal")).show(ctx, |ui| {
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
        if search.changed() {
            memory.selected = 0;
        }
        ui.add_space(6.0);
        let view = MenuView {
            document,
            library: scene_library,
            into: scene,
            entries_key,
            theme,
            canvas_style: canvas_style(theme),
        };
        action = if memory.query.trim().is_empty() {
            view.browse(ui, &entries, &mut memory, scene_kind)
        } else {
            search::show_search_results(ui, &view, &entries, &mut memory)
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
    match (action, opened_for) {
        (Some(MenuAction::Place { placing, input }), NodesMenuRequest::Canvas(place_at)) => {
            commands.push(commands::graph::AddNode {
                placing,
                place_at,
                input,
            });
        }
        (
            Some(MenuAction::Place {
                placing: Placing::Scene(place),
                ..
            }),
            NodesMenuRequest::Cell { scene, cell },
        ) => commands.push(commands::switcher::FillCell { scene, cell, place }),
        // Only scenes are offered for a cell.
        (Some(MenuAction::Place { .. }), NodesMenuRequest::Cell { .. }) => {}
        (Some(MenuAction::ImportFiles(format)), NodesMenuRequest::Canvas(place_at)) => {
            commands.push(commands::project::ImportDialog {
                filter: FileFilter::Format(format),
                place_at: Some(place_at),
            });
        }
        // Not offered for a cell.
        (Some(MenuAction::ImportFiles(_)), NodesMenuRequest::Cell { .. }) => {}
        (Some(MenuAction::Reveal(placing)), _) => {
            commands.push(commands::scene::RevealFile { placing });
        }
        (Some(MenuAction::CreateParticleScene(dimension)), _) => {
            commands.push(commands::scene::Add {
                scene: NewScene::Particles { dimension },
            });
        }
        (None, _) => {}
    }
}

/// The menu's entries, worked out once per [`EntriesKey`], never per frame: for a Switcher's
/// cell, when `for_a_cell`, the scenes giving an image only.
fn menu_entries(
    document: &Document,
    library: &SceneLibrary,
    into: SceneId,
    wire: Option<WireToFit>,
    for_a_cell: bool,
) -> Vec<MenuEntry> {
    let placed_in = document.scene(into).and_then(EntryInProject::authored_spec);
    let mut placeable = placeable::entries(document, library, into);
    if for_a_cell {
        placeable.retain(|entry| {
            matches!(entry.placing, Placing::Scene(_))
                && (entry.interface.as_deref()).is_some_and(|interface| {
                    (interface.main_outputs().iter())
                        .any(|output| output.contract.slot_type().is_function_of_a_position_2d())
                })
        });
    }
    // A particle renderer draws particles, which only a particle scene makes:
    // not offered elsewhere, though it may be placed there.
    if placed_in.map(AuthoredSceneSpec::kind) != Some(AuthoredSceneKind::Particles) {
        let particle_renderers = EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::Renderers)),
        };
        placeable.retain(|entry| !entry.spots.contains(&particle_renderers));
    }
    // Nothing shadows anything: an entry of the user's library is told from another of its name.
    let users_namesakes: BTreeSet<usize> = {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for entry in &placeable {
            *counts.entry(entry.name).or_default() += 1;
        }
        (placeable.iter().enumerate())
            .filter(|(_, entry)| counts.get(entry.name).is_some_and(|count| *count > 1))
            .filter(|(_, entry)| {
                matches!(&entry.placing, Placing::Scene(SceneToRun::Library(id))
                    if id.package == Package::User)
            })
            .map(|(index, _)| index)
            .collect()
    };
    let mut entries: Vec<MenuEntry> = (placeable.into_iter().enumerate())
        .map(|(index, entry)| {
            let name = if users_namesakes.contains(&index) {
                format!("{} {USERS_MARKER}", entry.name)
            } else {
                entry.name.to_owned()
            };
            let (name, browsed) = match grouped(&entry) {
                Some((group, browsed)) => (grouped_name(group, &name), browsed),
                None => (name, Browsed::AsItsName),
            };
            MenuEntry {
                as_placed: intrinsic_as_placed(document, &entry.placing, placed_in),
                fit: entry.fit(document, wire),
                newer_file_error: entry.newer_file_error.cloned(),
                belongs_to_project: entry.belongs_to_project(),
                has_file: placeable::file_of(document, library, &entry.placing).is_some(),
                search_keys: search::search_keys(entry.name, entry.metadata, &entry.spots),
                input_labels: (entry.interface.iter())
                    .flat_map(|interface| interface.inputs.iter())
                    // Unplaced: as a placement binding nothing shows them, in 2D.
                    .map(|input| {
                        let label = input.label(Dimension::Two).into_owned();
                        (input.contract.id.clone(), label)
                    })
                    .collect(),
                name,
                browsed,
                description: entry.metadata.description.clone(),
                spots: entry.spots.into_owned(),
                pick: Pick::Place(entry.placing),
            }
        })
        .collect();
    if !for_a_cell {
        entries.extend(import_files_entries(document, into, wire));
    }
    entries.extend(unloadable_entries(library));
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    entries
}

/// The group `entry` implements, and how browsing lists it: as the group, for the implementation
/// the group places before another is picked (`Group::default_implementation`), else not at all.
fn grouped(entry: &PlaceableEntry) -> Option<(Group, Browsed)> {
    let group = group_of(entry.interface.as_deref()?)?;
    let is_default = match &entry.placing {
        Placing::Scene(SceneToRun::Library(id)) => *id == group.default_implementation(),
        Placing::Scene(SceneToRun::Scene(_)) | Placing::Pack(_) | Placing::Intrinsic(_) => false,
    };
    let browsed = if is_default {
        Browsed::As(group.label())
    } else {
        Browsed::SearchOnly
    };
    Some((group, browsed))
}

/// The name of the entry importing files of `format`, with the extensions it
/// lists first.
pub(crate) fn import_files_entry_name(format: Format) -> String {
    let extensions = format.extensions();
    let first_extensions: Vec<&str> = extensions.iter().take(3).copied().collect();
    format!(
        "Import {} File ({}, ...)",
        format.name(),
        first_extensions.join(", ")
    )
}

/// An entry per format whose files are all placed with one interface
/// (`Format::shared_interface`), importing its files, a UiNode placed for
/// each: listed where the scenes of that interface are, found by every
/// extension of the format. See `291-Nodes Menu.md`.
fn import_files_entries(
    document: &Document,
    into: SceneId,
    wire: Option<WireToFit>,
) -> Vec<MenuEntry> {
    Format::iter()
        .filter_map(|format| match format.shared_interface() {
            // Each of its files declares its own interface: no entry imports them all.
            Ok(None) => None,
            Ok(Some(interface)) => Some(import_files_entry(
                document,
                into,
                wire,
                format,
                Ok(interface),
            )),
            // Kept, for the entry to show why it can't be placed.
            Err(error) => Some(import_files_entry(document, into, wire, format, Err(error))),
        })
        .collect()
}

/// The entry importing files of `format`, placed with `interface`.
fn import_files_entry(
    document: &Document,
    into: SceneId,
    wire: Option<WireToFit>,
    format: Format,
    interface: Result<Interface>,
) -> MenuEntry {
    let name = import_files_entry_name(format);
    let metadata = EntryMetadata {
        categories: BTreeSet::new(),
        keywords: (format.extensions().into_iter())
            .chain(format.keywords().iter().copied())
            .chain(["load"])
            .map(str::to_owned)
            .collect(),
        description: Some(format!(
            "Pick files to bring into the project - {} - a node placed for each.",
            format.plural_name()
        )),
    };
    let spots = (interface.as_ref())
        .map(|interface| scene_spots(interface, &metadata))
        .unwrap_or_default();
    let fit = document
        .verify_is_authored_scene(into)
        // Pins that don't load refuse it everywhere: they are all it places.
        .and_then(|()| interface.as_ref().map_err(Clone::clone))
        .and_then(|interface| match wire {
            None => Ok(Fits::default()),
            Some(wire) => placeable::fit(document, interface, None, wire),
        });
    MenuEntry {
        pick: Pick::ImportFiles(format),
        description: metadata.description.clone(),
        search_keys: search::search_keys(&name, &metadata, &spots),
        browsed: Browsed::AsItsName,
        name,
        spots,
        fit,
        belongs_to_project: false,
        has_file: false,
        newer_file_error: None,
        input_labels: BTreeMap::new(),
        as_placed: None,
    }
}

/// The library files that never loaded, each named after its file and refused with why: what
/// a search for one finds, rather than nothing. Not the modules, which the menu never lists.
fn unloadable_entries(library: &SceneLibrary) -> impl Iterator<Item = MenuEntry> + '_ {
    (library.load_errors())
        .filter(|(location, _)| !location.is_module() && library.entry_at(location).is_none())
        .map(|(location, error)| {
            let name = (location.file_stem()).map_or_else(|| location.to_string(), str::to_owned);
            MenuEntry {
                pick: Pick::Nothing,
                search_keys: search::search_keys(&name, &EntryMetadata::default(), &[]),
                browsed: Browsed::AsItsName,
                name,
                description: None,
                spots: Vec::new(),
                fit: Err(error.clone()),
                newer_file_error: None,
                belongs_to_project: false,
                has_file: false,
                input_labels: BTreeMap::new(),
                as_placed: None,
            }
        })
}

/// The UiNode intrinsic to a scene `placing` places, as placed in a scene
/// of `placed_in`; `None` for anything else.
fn intrinsic_as_placed(
    document: &Document,
    placing: &Placing,
    placed_in: Option<AuthoredSceneSpec>,
) -> Option<Arc<ProjectedNode>> {
    let Placing::Intrinsic(id) = placing else {
        return None;
    };
    let kind = intrinsic_ui_node_entry(id)?.kind.clone();
    Some(Arc::new(ProjectedNode::new(
        document.entries(),
        AuthoredUiNode::placing(kind),
        imagined_node(),
        placed_in?,
    )))
}

/// What the menu's views read.
struct MenuView<'a> {
    document: &'a Document,
    library: &'a SceneLibrary,
    into: SceneId,
    /// What the entries were worked out for, which keys what is worked out
    /// of them.
    entries_key: EntriesKey,
    theme: Theme,
    /// What the Inputs & Outputs grid draws its UiNodes with.
    canvas_style: CanvasStyle,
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
        let is_particles = scene_kind == Some(AuthoredSceneKind::Particles);
        // The Particles tab is a particle scene's: elsewhere it stays, greyed,
        // to say where its entries go.
        let greyed: Option<MainTab> = (!is_particles
            && (entries.iter()).any(|entry| {
                entry
                    .spots
                    .iter()
                    .any(|spot| spot.main_tab == MainTab::Particles)
            }))
        .then_some(MainTab::Particles);
        let fitting: Vec<&MenuEntry> = entries.iter().filter(|entry| entry.fits()).collect();
        let fitting_tabs: Vec<MainTab> = (MainTab::iter())
            .filter(|tab| greyed != Some(*tab))
            .filter(|tab| in_tab(&fitting, *tab).next().is_some())
            .collect();
        let Some(&first) = fitting_tabs.first() else {
            ui.weak("Nothing fits here.");
            return None;
        };
        let main_tabs: Vec<MainTab> = (MainTab::iter())
            .filter(|tab| fitting_tabs.contains(tab) || greyed == Some(*tab))
            .collect();
        // On opening: the dragged wire's type's tab, else the particles in a
        // particle scene.
        let mut main_tab = match memory.main_tab.filter(|tab| main_tabs.contains(tab)) {
            Some(tab) => tab,
            None => (self.wire_main_tab().into_iter())
                .chain(is_particles.then_some(MainTab::Particles))
                .find(|tab| fitting_tabs.contains(tab))
                .unwrap_or(first),
        };
        let mut action = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(MAIN_TABS_WIDTH);
                let labelled: Vec<(MainTab, &str)> =
                    main_tabs.iter().map(|tab| (*tab, tab.label())).collect();
                // Each in its family's colour, as its group boxes are.
                let color = |tab| match Family::of_tab(tab) {
                    Family::Unbound => None,
                    family => Some(family.color(self.theme)),
                };
                tabs(
                    ui,
                    &mut main_tab,
                    &labelled,
                    greyed.as_slice(),
                    color,
                    TabsDirection::Vertical,
                );
            });
            ui.separator();
            ui.vertical(|ui| {
                action = if greyed == Some(main_tab) {
                    particles_tab_outside_particle_scene(ui)
                } else {
                    self.show_main_tab(ui, &fitting, main_tab, memory)
                };
            });
        });
        memory.main_tab = Some(main_tab);
        action
    }

    /// The main tab of the type of the wire the menu was opened for.
    fn wire_main_tab(&self) -> Option<MainTab> {
        let wire_type = match self.entries_key.wire? {
            WireToFit::Dangling(DanglingWire::FromOutput(from))
            | WireToFit::Between(Wire { from, .. }) => self.document.output_type(from)?,
            WireToFit::Dangling(DanglingWire::ToInput(to)) => self.document.input_type(to)?,
        };
        Some(MainTab::of(&wire_type))
    }

    /// The main tab `main_tab`: by secondary tab where it has them
    /// (`MainTab::has_secondary_tabs`), then each tab its group boxes, or one flat grid.
    fn show_main_tab(
        &self,
        ui: &mut egui::Ui,
        fitting: &[&MenuEntry],
        main_tab: MainTab,
        memory: &mut MenuMemory,
    ) -> Option<MenuAction> {
        if main_tab == MainTab::InputsAndOutputs {
            return self.intrinsic_grid(ui, fitting);
        }
        let secondary_tab = if main_tab.has_secondary_tabs() {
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
                let clicked = tabs(
                    ui,
                    selected,
                    &labelled,
                    &[],
                    |_| None,
                    TabsDirection::Horizontal,
                );
                if let Some(clicked) = clicked {
                    (memory.secondary_tab_by_main_tab).insert(main_tab, clicked);
                }
            }
            secondary
        } else {
            None
        };
        let mut boxes: BTreeMap<Option<GroupBox>, Vec<&MenuEntry>> = BTreeMap::new();
        for (entry, spot) in in_tab(fitting, main_tab) {
            let group_box = match &spot.place {
                SpotPlace::GroupBox(group_box) => Some(group_box.clone()),
                SpotPlace::Flat => None,
                // The Inputs & Outputs grid's, which this tab is not.
                SpotPlace::Cell { .. } => continue,
            };
            if spot.secondary_tab == secondary_tab {
                let listed = boxes.entry(group_box).or_default();
                // Once per box, though it may have several spots there.
                if !listed.iter().any(|known| known.pick == entry.pick) {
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
        let mut cells: BTreeMap<(IntrinsicRow, &TypeColumn), &MenuEntry> = BTreeMap::new();
        for (entry, spot) in in_tab(fitting, MainTab::InputsAndOutputs) {
            if let SpotPlace::Cell { row, column } = &spot.place {
                cells.insert((*row, column), entry);
            }
        }
        let rows: BTreeSet<IntrinsicRow> = cells.keys().map(|(row, _)| *row).collect();
        let columns: BTreeSet<&TypeColumn> = cells.keys().map(|(_, column)| *column).collect();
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
                        for column in &columns {
                            ui.weak(&column.type_name);
                        }
                        ui.end_row();
                        for row in &rows {
                            for column in &columns {
                                match cells.get(&(*row, *column)) {
                                    Some(entry) => {
                                        if let Some(picked) = self.node_tile(ui, entry) {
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
            // Every box is drawn, scrolled away or not, and every tile of a
            // collapsed one, clipped: each stays in the AccessKit tree, for a
            // screen reader and `window.click`.
            let builder = egui::UiBuilder::new()
                .id_salt(("group_box", group_box))
                .max_rect(rect);
            let mut child = ui.new_child(builder);
            child.set_clip_rect(rect.intersect(painted.intersect(ui.clip_rect())));
            let color = group_box_family(main_tab, group_box.as_ref()).color(self.theme);
            let shown = self.group_box(
                &mut child,
                group_box.as_ref(),
                color,
                entries,
                layout,
                row_height,
            );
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
        color: Color32,
        entries: &[&MenuEntry],
        layout: &BoxLayout,
        row_height: f32,
    ) -> BoxEvent {
        let mut event = BoxEvent::Nothing;
        if let Some(group_box) = group_box {
            ui.horizontal(|ui| {
                ui.set_height(BOX_HEADER_HEIGHT);
                let title = match group_box_icon(group_box) {
                    Some(icon) => format!("{icon} {}", group_box.label()),
                    None => group_box.label().to_owned(),
                };
                ui.label(RichText::new(title).strong().color(color));
                if layout.can_expand {
                    let caret = if layout.expanded {
                        icons::CARET_DOWN
                    } else {
                        icons::CARET_RIGHT
                    };
                    if ui.small_button(caret).clicked() {
                        event = BoxEvent::Toggle;
                    }
                }
            });
        }
        let tiles_top = ui.cursor().min.y;
        egui::Grid::new(ui.scope_id().with("tiles")).show(ui, |ui| {
            for (index, entry) in entries.iter().enumerate() {
                if index % TILES_ACROSS == 0 && index != 0 {
                    ui.end_row();
                }
                if let Some(picked) = self.tile(ui, entry) {
                    event = BoxEvent::Action(picked);
                }
            }
        });
        if layout.can_expand {
            if !layout.expanded {
                fade_out(ui, tiles_top + layout.tiles_height, row_height / 2.0);
            }
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                    egui::pos2(ui.min_rect().left(), tiles_top + layout.tiles_height),
                    egui::vec2(ui.available_width(), BOX_FOOTER_HEIGHT),
                )),
                |ui| {
                    let label = if layout.expanded {
                        "Show less".to_owned()
                    } else {
                        format!("Show all {}", entries.len())
                    };
                    if ui.small_button(label).clicked() {
                        event = BoxEvent::Toggle;
                    }
                },
            );
        }
        event
    }

    /// `entry` drawn as the UiNode it places, as the canvas draws it, with
    /// its hover; placing it when clicked. A plain tile for one with nothing
    /// to draw.
    fn node_tile(&self, ui: &mut egui::Ui, entry: &MenuEntry) -> Option<MenuAction> {
        let Some(node) = &entry.as_placed else {
            return self.tile(ui, entry);
        };
        let mut discarded = CommandQueue::default();
        let no_updates = BTreeMap::new();
        let mut content = GraphContent::new(
            self.document,
            &no_updates,
            &mut discarded,
            BTreeMap::new(),
            Vec::new(),
            None,
            self.theme,
        );
        let response = show_node(ui, &mut content, imagined_node(), node, &self.canvas_style);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, entry.tile_name()));
        self.show_hover(&response, entry, &[]);
        if response.clicked() {
            entry.action(None)
        } else {
            None
        }
    }

    /// `entry`'s tile with its hover; what was done on it.
    fn tile(&self, ui: &mut egui::Ui, entry: &MenuEntry) -> Option<MenuAction> {
        let (response, action) = tile::show(ui, entry);
        self.show_hover(&response, entry, &[]);
        action
    }

    /// On hover of `entry`'s tile: its description, rendered as markdown,
    /// its other places in the menu (`other_paths`), and for a particle rule
    /// what placing it would turn off or write over.
    fn show_hover(&self, response: &egui::Response, entry: &MenuEntry, other_paths: &[String]) {
        if !response.hovered() {
            return;
        }
        let rule = match &entry.pick {
            Pick::Place(placing) => rule_of(self.library, self.document, placing),
            Pick::ImportFiles(_) | Pick::Nothing => None,
        };
        let has_something = entry.description.is_some()
            || !other_paths.is_empty()
            || rule.is_some()
            || entry.fit.is_err()
            || entry.newer_file_error.is_some();
        if !has_something {
            return;
        }
        response.clone().on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            if let Err(error) = &entry.fit {
                ui.colored_label(ui.visuals().warn_fg_color, error.to_string());
            }
            if let Some(error) = &entry.newer_file_error {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!(
                        "Its file no longer loads, so this is its last version that did: {error}"
                    ),
                );
            }
            if let Some(description) = &entry.description {
                let cache_id = egui::Id::unique("nodes_menu_description");
                let cache = ui.data_mut(|data| {
                    data.get_temp_mut_or_insert_with(cache_id, || {
                        Arc::new(Mutex::new(CommonMarkCache::default()))
                    })
                    .clone()
                });
                CommonMarkViewer::new().show(ui, &mut utils::lock(&cache), description);
            }
            if !other_paths.is_empty() {
                ui.weak(format!("Also in: {}", other_paths.join(", ")));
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
    tiles_height: f32,
    height: f32,
}

impl BoxLayout {
    fn new(rows: usize, expanded: bool, has_header: bool, row_height: f32) -> Self {
        let can_expand = has_header && rows > 1;
        let rows_shown = if can_expand && !expanded {
            COLLAPSED_ROWS
        } else {
            rows as f32
        };
        let tiles_height = rows_shown * row_height;
        let header = if has_header { BOX_HEADER_HEIGHT } else { 0.0 };
        let footer = if can_expand { BOX_FOOTER_HEIGHT } else { 0.0 };
        Self {
            expanded,
            can_expand,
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

/// The Particles tab outside a particle scene: where its entries go, and
/// the particle scene to create for them.
fn particles_tab_outside_particle_scene(ui: &mut egui::Ui) -> Option<MenuAction> {
    ui.label(RichText::new("Particle rules go in a particle scene.").strong());
    ui.add_space(6.0);
    let mut action = None;
    ui.horizontal(|ui| {
        for dimension in Dimension::iter() {
            let label = format!("Create a {} particle scene", dimension.label());
            if ui.button(label).clicked() {
                action = Some(MenuAction::CreateParticleScene(dimension));
            }
        }
    });
    action
}

/// The fitting entries listed in `main_tab`, with each of their spots there.
fn in_tab<'a>(
    entries: &'a [&'a MenuEntry],
    main_tab: MainTab,
) -> impl Iterator<Item = (&'a MenuEntry, &'a EntrySpot)> + 'a {
    (entries.iter()).flat_map(move |entry| {
        let spots = match entry.browsed {
            Browsed::AsItsName | Browsed::As(_) => entry.spots.as_slice(),
            Browsed::SearchOnly => &[],
        };
        (spots.iter())
            .filter(move |spot| spot.main_tab == main_tab)
            .map(move |spot| (*entry, spot))
    })
}

/// The family whose colour the header of `group_box` in `main_tab` takes: its tab's
/// (`Family::of_tab`), even where an entry's UiNode takes another once placed (a greyscale image
/// is grey). A particle renderer gives an image, every other particle box holds what contributes
/// to the system.
fn group_box_family(main_tab: MainTab, group_box: Option<&GroupBox>) -> Family {
    match (main_tab, group_box) {
        (MainTab::Particles, Some(GroupBox::Particles(ParticleBox::Renderers))) => Family::Images,
        (main_tab, _) => Family::of_tab(main_tab),
    }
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
        ParticleBox::Color => attribute_icon(ElementRole::Color),
        ParticleBox::Size => attribute_icon(ElementRole::Size),
        ParticleBox::Rotation => attribute_icon(ElementRole::Rotation),
        ParticleBox::Lifetime => attribute_icon(ElementRole::Lifetime),
        ParticleBox::Custom(_) => CUSTOM_ATTRIBUTE_ICON,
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

/// What the rule `placing` places declares, and a key changing whenever it
/// may have, which only keys the cache of what is worked out of it; `None`
/// for anything else.
fn rule_of(
    library: &SceneLibrary,
    document: &Document,
    placing: &Placing,
) -> Option<(Arc<RuleDeclaration>, u64)> {
    match placing {
        Placing::Scene(SceneToRun::Library(id)) => {
            let entry = library.find(id)?;
            Some((entry.rule()?.declaration.clone(), entry.version_hash()))
        }
        Placing::Scene(SceneToRun::Scene(id)) => {
            let derived = document.entries().rules.get(id)?;
            let rule = derived.rule.as_ref().ok()?;
            Some((rule.declaration.clone(), derived.source_hash()))
        }
        Placing::Pack(_) | Placing::Intrinsic(_) => None,
    }
}

/// What placing `rule` in the particle scene `into` would turn off or
/// override: a warning only, since the most recent change wins. Worked out
/// once per `rule_key` and compile of `into`.
fn rule_placing_notes(
    ui: &mut egui::Ui,
    document: &Document,
    into: SceneId,
    (rule, rule_key): (Arc<RuleDeclaration>, u64),
) {
    let key = (rule_key, document.compiled_scene_key(into).ok());
    let id = egui::Id::unique(("nodes_menu_rule_placing", rule_key));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::{GENERATOR, entry_id, library, scene};
    use coollab_scenes::EntryLocation;
    use slots::{EntryId, LibraryEntryId};

    /// An entry of the user's library is marked where another is named as it - a shipped one of
    /// its id - and only there.
    #[test]
    fn a_users_entry_named_as_another_is_marked_as_theirs() {
        let mut library = library().with_user_root("user");
        let user = |path: &str| EntryLocation::File {
            package: Package::User,
            path: path.to_owned(),
        };
        for location in [user("generator.fs"), user("mine.fs")] {
            library
                .add_or_replace_isf(&location, GENERATOR.into())
                .unwrap();
        }
        let user_id = |id: &str| LibraryEntryId::new(Package::User, EntryId::new(id).unwrap());
        let mut document = Document::new();
        let into = scene(&mut document);
        let entries = menu_entries(&document, &library, into, None, false);
        let named = |placing: Placing| {
            (entries.iter())
                .find(|entry| entry.pick == Pick::Place(placing.clone()))
                .map(|entry| entry.name.clone())
                .unwrap()
        };
        assert_eq!(named(Placing::from(entry_id("generator.fs"))), "generator");
        assert_eq!(
            named(Placing::from(user_id("generator"))),
            format!("generator {USERS_MARKER}")
        );
        assert_eq!(named(Placing::from(user_id("mine"))), "mine");
    }
}
