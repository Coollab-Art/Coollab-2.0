//! One module per command group, one file per command, so a command's Rust
//! path spells its id: `history.end_entry` is `commands::history::EndEntry`.
//! Always written that way at the call site - `AddNode` is both a command
//! and an edit, and the path is what tells them apart. See
//! `184-Command Ids and Groups.md`.

pub mod asset;
pub mod audio;
pub mod audio_levels;
pub mod audio_window;
pub mod canvas;
pub mod commands_registry;
pub mod conflicts;
pub mod controllers;
pub mod controllers_window;
pub mod debug_options;
pub mod document;
pub mod errors;
pub mod feedback;
pub mod gpu;
pub mod graph;
pub mod help;
pub mod history;
pub mod image_export_dialog;
pub mod log;
pub mod machine_settings;
pub mod nodes_menu;
pub mod palette;
pub mod preview;
pub mod process;
pub mod profiler;
pub mod project;
pub mod render;
pub mod runtime;
pub mod scene;
mod show_in_file_manager;
pub mod switcher;
pub mod table;
pub mod tasks;
pub mod user_settings;
pub mod virtual_controller;
pub mod window;

use crate::command::{Availability, Command, CommandContext};
use crate::document::Owner;
use crate::document::{
    AssetFile, AssetId, AssetPlan, AuthoredIdMinter, Document, Edit, EntryInProject, HeldBy,
    HolderId, NewVersion, NodeId, PortableAsset, PortableNode, PortableNodes, PortableScene,
    PortableWire, QualityTrade, SceneId, StoredKind, ValueAddress, WireInto, input_id,
    new_scene_id, wire_pin,
};
use compiler::particles::ParticleFilter;
use coollab_formats::intrinsic_ui_node_entry;
use coollab_formats::ui_graph;
use coollab_scenes::{LibraryLoad, MainTab, SceneLibrary};
use egui_noodle::{InPin, OutPin, Wire};
use scene_format::FileOnDisk;
use schemars::JsonSchema;
use slots::LibraryEntryId;
use slots::{Dimension, Interface};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// Every command the palette offers: the ones that take no arguments, since
/// the palette has none to give. `graph::AddNode` is not here -
/// `nodes_menu::Open` is, and collects the arguments. One line per command;
/// adding one here is part of adding a command. Then an "Enable" and a
/// "Disable" row per debug option, both always there so a user told to run
/// one gets the state they were told to, whatever they started from.
pub fn palette_commands() -> Vec<Box<dyn Command>> {
    let mut palette_commands: Vec<Box<dyn Command>> = vec![
        Box::new(history::Undo),
        Box::new(history::Redo),
        Box::new(canvas::Focus::default()),
        Box::new(nodes_menu::Open::default()),
        Box::new(process::Status),
        Box::new(process::Quit),
        Box::new(project::New),
        Box::new(table::New::default()),
        Box::new(scene::UpdateAllFromOrigin),
        Box::new(scene::ExportDialog),
        Box::new(scene::ImportDialog),
        Box::new(project::OpenDialog),
        Box::new(project::SaveAsDialog),
        Box::new(preview::Recompile),
        Box::new(preview::Play),
        Box::new(preview::Pause),
        Box::new(preview::ResetTime),
        Box::new(preview::ResumeAfterGpuCrash),
        Box::new(graph::ConvertToInput::default()),
        Box::new(graph::ConvertToLocalValue::default()),
        Box::new(image_export_dialog::Open),
        Box::new(image_export_dialog::Export),
        Box::new(image_export_dialog::ExportAndOverwrite),
        Box::new(debug_options::ResetAll),
        Box::new(log::Reveal),
        Box::new(help::About),
        Box::new(feedback::Open::default()),
        Box::new(tasks::StartDummy::default()),
    ];
    for scene in scene::NewScene::offered() {
        palette_commands.push(Box::new(scene::Add { scene }));
    }
    for option in crate::debug_options::all_options() {
        for value in option.values() {
            palette_commands.push(Box::new(debug_options::Set {
                id: option.id.to_owned(),
                value,
            }));
        }
    }
    palette_commands
}

/// Available only while every UiNode named is in the document.
fn require_nodes<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    match nodes
        .into_iter()
        .find(|node| !ctx.document.contains(**node))
    {
        Some(missing) => {
            Availability::unavailable(format!("node {missing} is no longer in the graph"))
        }
        None => Availability::Available,
    }
}

/// Available only while every UiNode named is one of a canvas: not a Switcher's clip, nor a
/// placement nested in an input.
fn require_canvas_nodes<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    match (nodes.into_iter()).find(|node| ctx.document.node(**node).is_none()) {
        Some(off_canvas) if ctx.document.contains(*off_canvas) => {
            Availability::unavailable(format!(
                "{off_canvas} is on no canvas: a Switcher's clip, or a placement nested in an input"
            ))
        }
        Some(missing) => require_nodes(ctx, [missing]),
        None => Availability::Available,
    }
}

/// Available only while `scene` is a graph of the document: what UiNodes are placed in.
fn require_graph_scene(ctx: &CommandContext, scene: SceneId) -> Availability {
    if ctx.document.scene_graph(scene).is_some() {
        Availability::Available
    } else if ctx.document.switcher(scene).is_some() {
        Availability::unavailable(format!(
            "scene {scene} is a Switcher: it holds clips in its grid, not nodes - fill one of its cells instead"
        ))
    } else if ctx.document.contains_scene(scene) {
        Availability::unavailable(format!("scene {scene} is no graph: it holds no nodes"))
    } else {
        require_scene(ctx, scene)
    }
}

/// Available only while every asset named is in the document.
fn require_assets<'a>(
    ctx: &CommandContext,
    assets: impl IntoIterator<Item = &'a AssetId>,
) -> Availability {
    match assets
        .into_iter()
        .find(|asset| ctx.document.asset(**asset).is_none())
    {
        Some(missing) => {
            Availability::unavailable(format!("asset {missing} is no longer in the project"))
        }
        None => Availability::Available,
    }
}

/// The open project's folder: where its files are.
fn project_folder<'a>(ctx: &'a CommandContext) -> Option<&'a Path> {
    ctx.projects
        .current
        .as_ref()
        .map(|project| project.folder())
}

/// Available only while `scene` is in the document.
fn require_scene(ctx: &CommandContext, scene: SceneId) -> Availability {
    if ctx.document.contains_scene(scene) {
        Availability::Available
    } else {
        Availability::unavailable(format!("scene {scene} is no longer in the project"))
    }
}

/// A scene a UiNode runs: an entry of the library, which the project
/// copies first, or a scene the project holds - one the user imported, or
/// another graph. Written `{ "library": <entry> }` or `{ "scene": "<id>" }`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SceneToRun {
    Library(LibraryEntryId),
    Scene(SceneId),
}

/// What a UiNode is placed from: a scene it runs, a particle scene of the
/// project packed into a particle scene's system, or a UiNode of the scene's
/// own, by its id (`coollab_formats::intrinsic_ui_node_entries`).
/// Written as a [`SceneToRun`], `{ "pack": "<scene id>" }`, or
/// `{ "intrinsic": "input.number" }`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Placing {
    Intrinsic(String),
    Pack(SceneId),
    #[serde(untagged)]
    Scene(SceneToRun),
}

impl From<LibraryEntryId> for SceneToRun {
    fn from(entry: LibraryEntryId) -> Self {
        SceneToRun::Library(entry)
    }
}

impl From<LibraryEntryId> for Placing {
    fn from(entry: LibraryEntryId) -> Self {
        Placing::Scene(SceneToRun::Library(entry))
    }
}

impl SceneToRun {
    /// What a command's name calls it: a library entry by its package and its id
    /// (`coollab::Disk`), which tell a user's entry from a shipped one of its id.
    pub(crate) fn name(&self) -> String {
        match self {
            SceneToRun::Library(entry) => entry.to_string(),
            SceneToRun::Scene(scene) => format!("scene {scene}"),
        }
    }

    /// The interface of the scene it runs - a function input picking it takes it as one, a
    /// particle rule's too; `None` when it is gone, or does not load. A UiNode placing it in a
    /// particle scene may have other pins ([`Placing::interface`]).
    fn scene_interface<'a>(&self, ctx: &'a CommandContext) -> Option<&'a Interface> {
        match self {
            SceneToRun::Library(entry) => ctx
                .library
                .find(entry)
                .map(|entry| entry.interface().as_ref()),
            SceneToRun::Scene(scene) => ctx
                .document
                .entries()
                .scenes
                .interface(*scene)
                .map(Arc::as_ref),
        }
    }

    /// Whether its interface is still being read, on a task (a project's ISF): a UiNode placing it
    /// shows its pins once it lands.
    pub(crate) fn is_pending(&self, ctx: &CommandContext) -> bool {
        match self {
            SceneToRun::Library(_) => false,
            SceneToRun::Scene(scene) => (ctx.document.compilable_scenes().get(*scene))
                .is_ok_and(|scene| scene.interface().is_pending()),
        }
    }

    /// Whether its pins are not known yet: still being read ([`Self::is_pending`]) and never read
    /// before - else a UiNode placing it shows the pins it last had meanwhile, and is wired by them
    /// (`344-ISF Interface on a Task.md`).
    pub(crate) fn has_no_pins_yet(&self, ctx: &CommandContext) -> bool {
        match self {
            SceneToRun::Library(_) => false,
            SceneToRun::Scene(scene) => {
                self.is_pending(ctx)
                    && (ctx.document.entries().scenes.latest_interface(*scene)).is_none()
            }
        }
    }

    /// Whether it may be placed: it loads, or it is still being read ([`Self::is_pending`]).
    fn is_placeable(&self, ctx: &CommandContext) -> bool {
        self.scene_interface(ctx).is_some() || self.is_pending(ctx)
    }

    /// Unavailable when it is gone.
    fn require(&self, ctx: &CommandContext) -> Availability {
        if self.is_placeable(ctx) {
            return Availability::Available;
        }
        match self {
            SceneToRun::Library(entry) => {
                Availability::from(&missing_library_entry(ctx.library, entry))
            }
            SceneToRun::Scene(scene) => {
                Availability::unavailable(format!("scene {scene} is no longer in the project"))
            }
        }
    }

    /// The project's scene: its copy of a library entry, copied now if it
    /// has none, or its own scene.
    fn scene(&self, ctx: &mut CommandContext) -> Result<SceneId> {
        match self {
            SceneToRun::Library(entry) => ensure_copy(ctx, entry),
            SceneToRun::Scene(scene) => Ok(*scene),
        }
    }
}

impl Placing {
    /// What a command's name calls it.
    fn name(&self) -> String {
        match self {
            Placing::Scene(scene) => scene.name(),
            Placing::Pack(scene) => format!("a pack of scene {scene}"),
            Placing::Intrinsic(id) => {
                intrinsic_ui_node_entry(id).map_or_else(|| id.clone(), |entry| entry.name.clone())
            }
        }
    }

    /// The pins of a UiNode placed from it in the authored scene `into` - a rule's in a particle
    /// scene (`Document::interface_placing`); `None` when it is gone, is not ready, or `into`
    /// may not hold it.
    fn interface(&self, ctx: &CommandContext, into: SceneId) -> Option<Arc<Interface>> {
        match self {
            Placing::Scene(SceneToRun::Library(entry)) => {
                let target = ctx.document.placement_target(into).ok()?;
                let to_place = ctx.library.find(entry)?.to_place().ok()?;
                to_place.interface_in(target).ok()?.ready().cloned()
            }
            Placing::Scene(SceneToRun::Scene(scene)) => {
                let interface = ctx.document.interface_placing(*scene, into).ok()?;
                if interface.is_pending() {
                    // Still being read: its UiNode shows the pins it last had meanwhile.
                    return ctx
                        .document
                        .entries()
                        .scenes
                        .latest_interface(*scene)
                        .cloned();
                }
                interface.ready().cloned()
            }
            Placing::Pack(scene) => ctx.document.pack_pins(*scene).cloned(),
            Placing::Intrinsic(id) => intrinsic_interface(id),
        }
    }

    /// The dimension a UiNode placed from it in the authored scene `into` binds its pins
    /// following the dimension to (`EntryToPlace::rule_dimension`): a particle scene's, for a
    /// rule. `None` as [`Self::interface`] is, and for whatever its wires bind.
    fn rule_dimension(&self, ctx: &CommandContext, into: SceneId) -> Option<Dimension> {
        let target = ctx.document.placement_target(into).ok()?;
        let to_place = match self {
            Placing::Scene(SceneToRun::Library(entry)) => {
                ctx.library.find(entry)?.to_place().ok()?
            }
            Placing::Scene(SceneToRun::Scene(scene)) => ctx.document.entry_to_place(*scene).ok()?,
            Placing::Pack(_) | Placing::Intrinsic(_) => return None,
        };
        to_place.rule_dimension(target).ok()?
    }

    /// Unavailable when it is gone.
    fn require(&self, ctx: &CommandContext) -> Availability {
        match self {
            Placing::Scene(scene) => scene.require(ctx),
            Placing::Pack(scene) => match ctx.document.pack_pins(*scene) {
                Some(_) => Availability::Available,
                None => Availability::from(&pack_not_loading(*scene)),
            },
            Placing::Intrinsic(id) => match intrinsic_interface(id) {
                Some(_) => Availability::Available,
                None => Availability::unavailable(format!(
                    "no node intrinsic to a scene has the id {id} - the nodes menu's {} tab lists them",
                    MainTab::InputsAndOutputs.label()
                )),
            },
        }
    }
}

/// The pins of the UiNode intrinsic to a scene of the id `id`; `None` for no such UiNode.
fn intrinsic_interface(id: &str) -> Option<Arc<Interface>> {
    (intrinsic_ui_node_entry(id)?.kind.own_interface()?)
        .ok()
        .map(Arc::new)
}

/// Unavailable when it is gone, or when the scene `into` may not hold it -
/// what the nodes menu greys it for (`placeable::entries`), asked without
/// copying anything into the project.
fn require_placeable_in(placing: &Placing, ctx: &CommandContext, into: SceneId) -> Availability {
    if let unavailable @ Availability::Unavailable { .. } = placing.require(ctx) {
        return unavailable;
    }
    let document: &Document = ctx.document;
    let placeable = match placing {
        Placing::Scene(SceneToRun::Library(entry)) => {
            (ctx.library.find(entry)).map_or(Ok(()), |entry| {
                (entry.to_place()?)
                    .is_placed_as_rule_in(document.placement_target(into)?.kind)
                    .map(|_| ())
            })
        }
        Placing::Scene(SceneToRun::Scene(entry)) => (document.kind_placing(*entry, into))
            .and_then(|kind| document.verify_may_place(into, &kind, &document.placements())),
        Placing::Pack(packed) => {
            let pack = StoredKind::placing_pack(*packed);
            document.verify_may_place(into, &pack, &document.placements())
        }
        Placing::Intrinsic(id) => match intrinsic_ui_node_entry(id) {
            Some(entry) => document.verify_may_hold(into, &entry.kind),
            None => Ok(()),
        },
    };
    Availability::from(&placeable)
}

/// The error of packing the particle scene `scene`, which does not load.
fn pack_not_loading(scene: SceneId) -> Error {
    user_error!("the particle scene {scene} does not load, so it can't be packed")
        .fix("show it: its errors say what to fix")
}

/// What every command that names a library entry answers when `library` lacks it: wait while
/// the library is still loading, else check its file.
fn missing_library_entry(library: &SceneLibrary, entry_id: &LibraryEntryId) -> Error {
    match library.load_state() {
        LibraryLoad::Loading => {
            user_error!("the library has not read '{entry_id}' yet, still loading its files")
                .fix("wait for it to finish loading")
        }
        LibraryLoad::Loaded => user_error!("no library entry is '{entry_id}'")
            .fix("check it exists in a library folder, and no other entry has its id"),
    }
}

/// The project's copy of the library entry `entry_id`, copied now unless
/// the project already holds one of its version depending on what the library
/// resolves its dependencies to now (`Document::copy_edits`): a project runs its
/// own copies, never the library's files (`211-Scenes and Library Copies.md`).
fn ensure_copy(ctx: &mut CommandContext, entry_id: &LibraryEntryId) -> Result<SceneId> {
    let entry = ctx
        .library
        .find(entry_id)
        .with_internal_context(|| format!("copying {entry_id}, which the library lacks"))?;
    let version = NewVersion::of_entry(entry);
    let (id, edits) = (ctx.document).copy_edits(entry.display_name(), version, ctx.library)?;
    for edit in edits {
        ctx.apply(edit)?;
    }
    Ok(id)
}

/// Adds `scene`, renamed when a scene of the project already has its name
/// (`Document::unused_copy_name`), answering its new id.
fn add_copy(ctx: &mut CommandContext, scene: PortableScene) -> Result<SceneId> {
    let id = new_scene_id()?;
    let scene = PortableScene {
        name: ctx.document.unused_copy_name(&scene.name),
        ..scene
    };
    ctx.apply(Edit::AddCopy { id, scene })?;
    Ok(id)
}

/// What placing `placing` in the authored scene `scene` puts there: a UiNode
/// running the project's copy of a library entry, or a scene of the
/// project, or placing a particle rule, or a UiNode intrinsic to the scene, an
/// Input or an Output declaring an id no other of `scene` declares. A user
/// error on what a scene of its kind may not hold (`UiNodeKind::may_be_placed_in`).
fn placed_kind(ctx: &mut CommandContext, placing: &Placing, scene: SceneId) -> Result<StoredKind> {
    let kind = match placing {
        Placing::Scene(to_run) => {
            if !to_run.is_placeable(ctx) {
                return Err(user_error!("{} is gone", to_run.name()).fix("place another scene"));
            }
            let entry = to_run.scene(ctx)?;
            ctx.document.kind_placing(entry, scene)?
        }
        Placing::Pack(packed) => {
            if ctx.document.pack_pins(*packed).is_none() {
                return Err(pack_not_loading(*packed));
            }
            StoredKind::placing_pack(*packed)
        }
        Placing::Intrinsic(id) => {
            let entry = intrinsic_ui_node_entry(id)
                .with_context(|| format!("no node intrinsic to a scene has the id {id}"))
                .fix(format!(
                    "pick one in the nodes menu's {} tab",
                    MainTab::InputsAndOutputs.label()
                ))?;
            ctx.document.with_slot_id_free_in(scene, entry.kind.clone())
        }
    };
    ctx.document.verify_may_hold(scene, &kind)?;
    Ok(kind)
}

/// What [`add_portable_nodes`] does with the parts of their graphs'
/// archetypes the UiNodes play.
#[derive(Clone, Copy)]
enum ArchetypeParts {
    /// A whole scene brought in: its UiNodes play their parts there.
    Keep,
    /// Copies into a scene that has its own: they play none, so the scene
    /// never gains a second UiNode playing one of its parts.
    Strip,
}

/// Adds the UiNodes `nodes` to `scene`, moved by `offset`, with their slot
/// values and the wires between them, under fresh ids - so the same UiNodes can
/// be added twice - but those `given`, sharing the scenes and files the project
/// already holds and adding the others. A UiNode owned by another of them, or by one of
/// `kept_owners` (UiNodes of the document left where they are), is nested in its owner; one whose
/// owner stays behind is a UiNode of its own. Returns each UiNode's new id by its old one.
fn add_portable_nodes(
    ctx: &mut CommandContext,
    nodes: PortableNodes,
    scene: SceneId,
    offset: egui::Vec2,
    parts: ArchetypeParts,
    given: &BTreeMap<NodeId, NodeId>,
    kept_owners: &BTreeSet<NodeId>,
) -> Result<BTreeMap<NodeId, NodeId>> {
    // The files first: the scenes name them.
    let mut assets = BTreeMap::new();
    for (id, portable) in nodes.assets {
        let kept = add_portable_asset(ctx, id, portable)?;
        assets.insert(id, kept);
    }
    // Each copy's id here first, then the new ones added: one names the others it depends on by
    // their ids here, and shares a copy of this project only when those are the same here too.
    let mut pasted = PastedCopies {
        portable: (nodes.scenes.into_iter())
            .map(|(id, portable)| {
                let portable = portable
                    .with_assets_renamed(|asset| assets.get(&asset).copied().unwrap_or(asset));
                (id, portable)
            })
            .collect(),
        kept: BTreeMap::new(),
        to_add: Vec::new(),
    };
    let ids: Vec<SceneId> = pasted.portable.keys().copied().collect();
    for id in ids {
        pasted.keep(ctx.document, id)?;
    }
    let PastedCopies {
        kept: mut scenes,
        to_add,
        ..
    } = pasted;
    for (id, portable) in to_add {
        let scene = PortableScene {
            name: ctx.document.unused_copy_name(&portable.name),
            ..portable
        };
        ctx.apply(Edit::AddCopy { id, scene })?;
    }
    // Shared only when the project holds the same cells: a table edited since
    // it was copied is pasted as a table of its own.
    for (id, portable) in nodes.tables {
        let same_here = ctx
            .document
            .scene(id)
            .is_some_and(|here| here.table() == Some(&portable.table));
        let kept = if same_here {
            id
        } else {
            let new_id = new_scene_id()?;
            ctx.apply(Edit::AddTable {
                id: new_id,
                name: portable.name,
                origin: portable.origin,
                metadata: portable.metadata,
                table: portable.table,
            })?;
            new_id
        };
        scenes.insert(id, kept);
    }

    let rename_scene = |old: SceneId| scenes.get(&old).copied().unwrap_or(old);
    let added = pasted_ids(&nodes.nodes, rename_scene, given, ctx.node_ids, scene);
    let owner_here = |node: NodeId| {
        (added.get(&node).copied()).or_else(|| kept_owners.contains(&node).then_some(node))
    };
    let (ordered, held) = split_held(owners_first(nodes.nodes));
    let held_ids: BTreeSet<NodeId> = held.iter().map(|node| node.id).collect();
    let (mut held_wires, mut wires): (Vec<PortableWire>, Vec<PortableWire>) =
        (nodes.wires.into_iter()).partition(|PortableWire { wire, .. }| {
            held_ids.contains(&wire.from.node) || held_ids.contains(&wire.to.node)
        });
    let mut paste = Paste {
        scene,
        offset,
        parts,
        rename_scene: &rename_scene,
        added: &added,
        owner_here: &owner_here,
        filters: Vec::new(),
        dropped: BTreeSet::new(),
    };
    for node in ordered {
        paste.add(ctx, node, &mut wires)?;
    }
    for PortableWire { wire, conversion } in wires {
        let (Some(from), Some(to)) = (added.get(&wire.from.node), added.get(&wire.to.node)) else {
            continue;
        };
        ctx.apply(Edit::AddWire {
            wire: Wire {
                from: OutPin {
                    node: *from,
                    ..wire.from
                },
                to: InPin {
                    node: *to,
                    ..wire.to
                },
            },
            conversion,
        })?;
    }
    // Once the wires whose bridges hold some of them are there.
    for node in held {
        paste.add(ctx, node, &mut held_wires)?;
    }
    let filters = paste.filters;
    // Once every copy has its id: a source copied too is its copy, any other kept while it is in
    // the copy's scene - one of another scene would pass no particle, the Inspector showing it as
    // passing every one.
    for (id, mut filter) in filters {
        let scene = ctx.document.scene_of(id);
        filter.sources = (filter.sources.iter())
            .map(|source| added.get(source).copied().unwrap_or(*source))
            .filter(|source| scene.is_some() && ctx.document.scene_of(*source) == scene)
            .collect();
        ctx.apply(Edit::SetFilter { id, filter })?;
    }
    Ok(added)
}

/// `nodes`, holders first, split into those the canvas holds - its UiNodes, and the placements
/// nested in them - and those its graph holds off it, with the placements nested in them, each
/// part keeping their order.
fn split_held(nodes: Vec<PortableNode>) -> (Vec<PortableNode>, Vec<PortableNode>) {
    let mut held_ids = BTreeSet::new();
    let (mut on_canvas, mut held) = (Vec::new(), Vec::new());
    for node in nodes {
        let is_held = match &node.owner {
            Some(Owner::Held(_)) => true,
            Some(Owner::Input { node: holder, .. }) => held_ids.contains(holder),
            None => false,
        };
        if is_held {
            held_ids.insert(node.id);
            held.push(node);
        } else {
            on_canvas.push(node);
        }
    }
    (on_canvas, held)
}

/// What [`add_portable_nodes`] adds each UiNode with.
struct Paste<'a, R: Fn(SceneId) -> SceneId, O: Fn(NodeId) -> Option<NodeId>> {
    scene: SceneId,
    offset: egui::Vec2,
    parts: ArchetypeParts,
    rename_scene: &'a R,
    /// Each UiNode's new id, by its old one.
    added: &'a BTreeMap<NodeId, NodeId>,
    /// The id here of what holds a UiNode, by its old one: its copy, or one of the document left
    /// where it is.
    owner_here: &'a O,
    /// The filters to set once every copy has its id.
    filters: Vec<(NodeId, ParticleFilter<NodeId>)>,
    /// The new ids of the placements left out, nothing here to hold them - the wire whose bridge
    /// they route was not pasted, the scene draws with a renderer already or is no particle
    /// scene -: what is nested in them is left out with them.
    dropped: BTreeSet<NodeId>,
}

impl<R: Fn(SceneId) -> SceneId, O: Fn(NodeId) -> Option<NodeId>> Paste<'_, R, O> {
    /// Adds `node`: on the canvas, nested in the input it feeds through one of `wires`, which is
    /// then no wire of the canvas, or held by its graph off the canvas, as the renderer of a
    /// particle scene drawing with none, or as a step of the bridge of a wire pasted with it.
    fn add(
        &mut self,
        ctx: &mut CommandContext,
        node: PortableNode,
        wires: &mut Vec<PortableWire>,
    ) -> Result<()> {
        let scene = self.scene;
        let id = *(self.added.get(&node.id)).internal_context("a pasted node given no id")?;
        let mut kind = node.kind.clone().with_scenes_renamed(self.rename_scene);
        match self.parts {
            ArchetypeParts::Keep => {}
            ArchetypeParts::Strip => kind.clear_archetype_part(),
        }
        // A pack copied where none may be (a node graph, a particle scene of
        // another dimension) runs its particle scene on its own instead.
        if let Some(packed) = kind.packed()
            && ctx.document.verify_may_hold(scene, &kind).is_err()
        {
            kind = StoredKind::placing_scene(packed);
        }
        let kind = ctx.document.with_slot_id_free_in(scene, kind);
        // Held by its holder's copy; one whose holder stays behind is a UiNode of its own.
        let owner_here = self.owner_here;
        let owner = (node.owner).and_then(|owner| match owner {
            Owner::Input { node, input } => Some(Owner::Input {
                node: owner_here(node)?,
                input,
            }),
            Owner::Held(HeldBy::BridgeStep { wire, hop }) => {
                Some(Owner::Held(HeldBy::BridgeStep {
                    wire: WireInto {
                        node: owner_here(wire.node)?,
                        input: wire.input,
                    },
                    hop,
                }))
            }
            Owner::Held(HeldBy::Renderer) => Some(Owner::Held(HeldBy::Renderer)),
        });
        if (owner.as_ref().and_then(Owner::fed))
            .is_some_and(|(owner, _)| self.dropped.contains(&owner))
        {
            self.dropped.insert(id);
            return Ok(());
        }
        // The wire into the input it feeds, which nesting it holds: never added as a wire.
        let nesting = match &owner {
            Some(Owner::Input { input, .. }) => {
                (wires.iter()).position(|PortableWire { wire, .. }| {
                    wire.from.node == node.id
                        && wire.to.input == input_id(input.as_str())
                        && owner_here(wire.to.node) == owner.as_ref().and_then(Owner::node)
                })
            }
            Some(Owner::Held(_)) | None => None,
        };
        match (nesting, owner) {
            (Some(nesting), Some(Owner::Input { node: owner, input })) => {
                // Kept for where its scene has several outputs fitting the input, the one wired
                // telling which.
                let output = wires.remove(nesting).wire.from.output;
                ctx.apply(Edit::AddOwned {
                    id,
                    owner: owner.into(),
                    input,
                    chosen_output: Some(output),
                    kind,
                    values_set_by_owner: node.values_set_by_owner,
                })?;
            }
            (_, Some(Owner::Held(held_by))) => {
                let held_by = held_by.map_wire(|wire| wire_pin(&wire));
                // Its id derives from its holder's: one there already is this scene's own.
                let holder_is_here = match held_by {
                    HeldBy::BridgeStep { wire, .. } => ctx.document.wire_into(wire).is_some(),
                    HeldBy::Renderer => {
                        (ctx.document.scene(scene)).is_some_and(EntryInProject::is_particle_scene)
                    }
                };
                if !holder_is_here || ctx.document.contains(id) {
                    self.dropped.insert(id);
                    return Ok(());
                }
                ctx.apply(Edit::AddHeld {
                    id,
                    scene,
                    held_by,
                    kind,
                })?;
            }
            (_, Some(Owner::Input { .. }) | None) => {
                ctx.apply(Edit::AddNode {
                    id,
                    scene,
                    kind,
                    pos: node.pos + self.offset,
                })?;
                if !node.values_set_by_owner.is_empty() {
                    ctx.apply(Edit::SetValuesSetByOwner {
                        id,
                        values_set_by_owner: node.values_set_by_owner,
                    })?;
                }
            }
        }
        for (input, value) in node.slot_values {
            ctx.apply(Edit::SetSlotValue {
                id: id.into(),
                input,
                value: Some(value),
            })?;
        }
        for (slot, table) in node.tables {
            ctx.apply(Edit::AddNodeTable {
                node: id,
                slot,
                table,
            })?;
        }
        if !node.enabled {
            ctx.apply(Edit::SetEnabled { id, enabled: false })?;
        }
        let QualityTrade {
            resolution_scale,
            bake_setting,
        } = node.quality;
        if resolution_scale != QualityTrade::default().resolution_scale {
            ctx.apply(Edit::SetResolutionScale {
                id,
                scale: resolution_scale,
            })?;
        }
        if bake_setting != QualityTrade::default().bake_setting {
            ctx.apply(Edit::SetBake {
                id,
                bake: bake_setting,
            })?;
        }
        if !node.filter.lets_every_particle_pass() {
            self.filters.push((id, node.filter));
        }
        for pin in node.split_pins {
            ctx.apply(Edit::SetSplit {
                id,
                pin,
                split: true,
            })?;
        }
        Ok(())
    }
}

/// `nodes`, each UiNode one of them owns after its owner: nested in it, it is added once its owner
/// is there.
fn owners_first(mut nodes: Vec<PortableNode>) -> Vec<PortableNode> {
    let mut ordered = Vec::with_capacity(nodes.len());
    while !nodes.is_empty() {
        let pending: BTreeSet<NodeId> = nodes.iter().map(|node| node.id).collect();
        let (ready, waiting): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|node| {
            let owner = node.owner.as_ref().and_then(Owner::fed);
            !owner.is_some_and(|(owner, _)| owner != node.id && pending.contains(&owner))
        });
        if ready.is_empty() {
            // A cycle of owners, which only a bug makes: added in any order.
            ordered.extend(waiting);
            break;
        }
        ordered.extend(ready);
        nodes = waiting;
    }
    ordered
}

/// The id each of `nodes` takes once added to `into`, by its id there: the one `given`, else
/// minted - or for a placement another of them holds, or the wire into it, derived from its
/// holder's (`Owner::derived_id`) as every held placement's is, from the scene it places once
/// `rename_scene` names it here, and for a particle scene's renderer, from `into`.
fn pasted_ids(
    nodes: &[PortableNode],
    rename_scene: impl Fn(SceneId) -> SceneId,
    given: &BTreeMap<NodeId, NodeId>,
    minter: &mut AuthoredIdMinter,
    into: SceneId,
) -> BTreeMap<NodeId, NodeId> {
    let is_pasted = |id: NodeId| nodes.iter().any(|node| node.id == id);
    let mut added = BTreeMap::new();
    let mut owned = Vec::new();
    for node in nodes {
        match (&node.owner, node.kind.scene()) {
            (Some(Owner::Held(HeldBy::Renderer)), _) => {
                let id = NodeId::placing(ui_graph::implicit_renderer_id(into));
                added.insert(node.id, id);
            }
            (Some(owner), Some(scene)) if owner.node().is_some_and(is_pasted) => {
                owned.push((node, owner, scene));
            }
            _ => {
                let id = given.get(&node.id).copied();
                added.insert(node.id, id.unwrap_or_else(|| minter.mint()));
            }
        }
    }
    // Owners first: each round derives the ids of the UiNodes whose owner has one.
    while !owned.is_empty() {
        let before = owned.len();
        owned.retain(|(node, owner, scene)| {
            let Some(&owner_id) = owner.node().and_then(|owner| added.get(&owner)) else {
                return true;
            };
            let id = owner.derived_id(owner_id, rename_scene(*scene));
            added.insert(node.id, id.unwrap_or_else(|| minter.mint()));
            false
        });
        if owned.len() == before {
            // A cycle of owners, which only a bug makes: each gets an id of its own.
            for (node, _, _) in owned.drain(..) {
                added.insert(node.id, minter.mint());
            }
        }
    }
    added
}

/// Gives the UiNode or the placement `id` the id `new_id`, and what `change` makes of it: removed
/// with the placements nested in it, then added again as they were, each nested under the id
/// derived from its new holder's (`ui_graph::owned_id`), the wires into and out of them, the
/// filters naming them and the controller mappings driving them following them. A nested or held
/// placement's id derives from what holds it, so one expanded into a UiNode of its own, or
/// collapsed into an input, takes another, which no placement placed there later can take again.
fn add_again_under_id(
    ctx: &mut CommandContext,
    id: NodeId,
    new_id: NodeId,
    change: impl FnOnce(&mut PortableNode),
) -> Result<()> {
    let scene = (ctx.document.scene_of(id))
        .with_internal_context(|| format!("node {id} is in no scene"))?;
    let mut portable = PortableNodes::of(ctx.document, &BTreeSet::from([id]), project_folder(ctx));
    let root = (portable.nodes.iter_mut().find(|node| node.id == id))
        .with_internal_context(|| format!("node {id} is gone"))?;
    change(root);
    // Its owner stays where it is: nested in it again, collapsed into one of its inputs.
    let kept_owners: BTreeSet<NodeId> = root
        .owner
        .as_ref()
        .and_then(Owner::node)
        .into_iter()
        .collect();
    let nesting = (root.owner.as_ref().and_then(Owner::fed))
        .map(|(owner, input)| (owner, input_id(input.as_str())));
    let moved: BTreeSet<NodeId> = portable.nodes.iter().map(|node| node.id).collect();
    let mut outside: BTreeSet<Wire<NodeId>> = (moved.iter())
        .flat_map(|node| ctx.document.wires_of(*node))
        .filter(|wire| !moved.contains(&wire.from.node) || !moved.contains(&wire.to.node))
        .collect();
    // Nested in an input, it feeds it as a wire would: wired into it once on the canvas.
    if let Some(at) = ctx.document.nested_at(id)
        && let Some(holder) = at.holder.node()
    {
        outside.insert(Wire {
            from: OutPin {
                node: id,
                output: ctx.document.nested_output(id)?,
            },
            to: InPin {
                node: holder,
                input: input_id(at.input.as_str()),
            },
        });
    }
    // The wire into the input it now feeds is the one nesting it holds.
    if let Some(wire) = (outside.iter())
        .find(|wire| wire.from.node == id && Some((wire.to.node, wire.to.input)) == nesting)
        .copied()
    {
        outside.remove(&wire);
        portable.wires.push(PortableWire {
            wire,
            conversion: None,
        });
    }
    let outside: Vec<_> = (outside.into_iter())
        .map(|wire| (wire, ctx.document.wire_conversion(wire.to).cloned()))
        .collect();
    let filters: Vec<_> = (ctx.document.nodes())
        .filter(|(node, _)| !moved.contains(node))
        .filter(|(_, node)| {
            (node.payload.node.filter().sources.iter()).any(|it| moved.contains(it))
        })
        .map(|(node, it)| (node, it.payload.node.filter().clone()))
        .collect();
    // Removing a UiNode removes its mappings: they are added back, onto the UiNode as it is now.
    let mappings: Vec<_> = (ctx.document.controller_mappings())
        .filter(|(_, mapping)| (mapping.target.node()).is_some_and(|node| moved.contains(&node)))
        .map(|(id, mapping)| (id, mapping.clone()))
        .collect();
    for node in &moved {
        // One nested in another is gone with it.
        if ctx.document.contains(*node) {
            ctx.apply(Edit::RemoveNode(*node))?;
        }
    }
    let added = add_portable_nodes(
        ctx,
        portable,
        scene,
        egui::Vec2::ZERO,
        ArchetypeParts::Keep,
        &BTreeMap::from([(id, new_id)]),
        &kept_owners,
    )?;
    let renamed = |node: NodeId| added.get(&node).copied().unwrap_or(node);
    for (wire, conversion) in outside {
        let wire = Wire {
            from: OutPin {
                node: renamed(wire.from.node),
                ..wire.from
            },
            to: InPin {
                node: renamed(wire.to.node),
                ..wire.to
            },
        };
        ctx.apply(Edit::AddWire { wire, conversion })?;
    }
    for (node, mut filter) in filters {
        filter.sources = filter.sources.into_iter().map(renamed).collect();
        ctx.apply(Edit::SetFilter { id: node, filter })?;
    }
    for (id, mut mapping) in mappings {
        if let ValueAddress::Input {
            holder: HolderId::Node(node),
            ..
        } = &mut mapping.target
        {
            *node = renamed(*node);
        }
        ctx.apply(Edit::AddControllerMapping { id, mapping })?;
    }
    Ok(())
}

/// The copies pasted UiNodes run, each kept as one of this project: the same, a copy this project
/// holds of its origin depending on the same copies (`Document::copy_like`), or one added.
struct PastedCopies {
    /// By their ids in the project they come from, their assets named here.
    portable: BTreeMap<SceneId, PortableScene>,
    /// The copy here standing for each, by its id there.
    kept: BTreeMap<SceneId, SceneId>,
    /// The copies to add, depending on copies named here.
    to_add: Vec<(SceneId, PortableScene)>,
}

impl PastedCopies {
    /// The copy here standing for the one at `id` there, those it depends on kept first; `id`
    /// itself for one the paste does not carry.
    fn keep(&mut self, document: &Document, id: SceneId) -> Result<SceneId> {
        if let Some(kept) = self.kept.get(&id) {
            return Ok(*kept);
        }
        let Some(portable) = self.portable.get(&id).cloned() else {
            return Ok(id);
        };
        // Known before what it depends on is: a cycle of imports ends here.
        let added = new_scene_id()?;
        self.kept.insert(id, added);
        let mut renamed = BTreeMap::new();
        for dependency in portable.dependencies.ids() {
            renamed.insert(dependency, self.keep(document, dependency)?);
        }
        let portable = PortableScene {
            dependencies: (portable.dependencies)
                .renamed(|old| renamed.get(&old).copied().unwrap_or(old)),
            ..portable
        };
        let is_the_same_here = document.scene(id).is_some_and(|here| {
            here.copy_source() == Some(&portable.source)
                && here.dependencies() == &portable.dependencies
        });
        let kept = if is_the_same_here {
            id
        } else if let Some(shared) = document.copy_like(&portable) {
            shared
        } else {
            self.to_add.push((added, portable));
            added
        };
        if kept != added {
            for (_, scene) in &mut self.to_add {
                let dependencies = std::mem::take(&mut scene.dependencies);
                scene.dependencies =
                    dependencies.renamed(|other| if other == added { kept } else { other });
            }
        }
        self.kept.insert(id, kept);
        Ok(kept)
    }
}

/// The asset `portable` is in this project, answered by id: the same when it
/// comes from this project or its file was unpacked into it already, the
/// project's asset of the same bytes, or one added - copied in from the
/// project it comes from, or linked where that one linked it.
fn add_portable_asset(
    ctx: &mut CommandContext,
    id: AssetId,
    portable: PortableAsset,
) -> Result<AssetId> {
    if ctx.document.asset(id).is_some() {
        return Ok(id);
    }
    let PortableAsset { mut asset, file } = portable;
    match (&mut asset.file, file, asset.content_hash) {
        (AssetFile::Stored { .. }, Some(path), Some(content_hash)) => {
            let file = FileOnDisk {
                path,
                content_hash: Some(content_hash),
            };
            let mut plan = AssetPlan::new();
            let kept = plan.asset_for(ctx.document, &file, None, None)?;
            for edit in plan.into_edits() {
                ctx.apply(edit)?;
            }
            return Ok(kept);
        }
        // Relative to the other project's folder.
        (
            AssetFile::Linked {
                relative, absolute, ..
            },
            _,
            _,
        ) => *relative = absolute.clone(),
        // Unpacked into the project already.
        (AssetFile::Stored { .. }, _, _) => asset.copy_from = None,
    }
    ctx.apply(Edit::AddAsset { id, asset })?;
    Ok(id)
}
