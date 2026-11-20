//! One module per command group, one file per command, so a command's Rust
//! path spells its id: `history.end_entry` is `commands::history::EndEntry`.
//! Always written that way at the call site - `AddNode` is both a command
//! and an edit, and the path is what tells them apart. See
//! `184-Command Ids and Groups.md`.

pub mod asset;
pub mod canvas;
pub mod commands_registry;
pub mod conflicts;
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
pub mod table;
pub mod tasks;
pub mod user_settings;
pub mod window;

use crate::command::{Availability, Command, CommandContext};
use crate::document::{
    AssetFile, AssetId, AssetPlan, Edit, NewVersion, NodeId, PortableAsset, PortableNodes,
    PortableScene, SceneId, SceneNode, UiNodeKind, new_scene_id,
};
use coollab_formats::graph_ui_nodes;
use coollab_scenes::SceneInLibraryId;
use egui_noodle::{InPin, OutPin, Wire};
use scene_format::FileOnDisk;
use schemars::JsonSchema;
use slots::Interface;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use utils::{OptionExt, Result, user_error};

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
        Box::new(scene::Add),
        Box::new(table::New::default()),
        Box::new(scene::UpdateAllFromOrigin),
        Box::new(scene::ExportDialog),
        Box::new(scene::ImportDialog),
        Box::new(project::OpenDialog),
        Box::new(project::SaveAsDialog),
        Box::new(preview::Recompile),
        Box::new(preview::Restart),
        Box::new(image_export_dialog::Open),
        Box::new(image_export_dialog::Export),
        Box::new(image_export_dialog::ExportAndOverwrite),
        Box::new(debug_options::ResetAll),
        Box::new(log::Reveal),
        Box::new(help::About),
        Box::new(feedback::Open::default()),
        Box::new(tasks::StartDummy::default()),
    ];
    for option in crate::debug_options::all_options() {
        for value in [true, false] {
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
        Some(missing) => Availability::Unavailable {
            reason: format!("node {missing} is no longer in the graph"),
        },
        None => Availability::Available,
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
        Some(missing) => Availability::Unavailable {
            reason: format!("asset {missing} is no longer in the project"),
        },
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
    match ctx.document.contains_scene(scene) {
        true => Availability::Available,
        false => Availability::Unavailable {
            reason: format!("scene {scene} is no longer in the project"),
        },
    }
}

/// What a node is placed from: an entry of the library, which the project
/// copies first, a scene the project holds - one the user imported, or
/// another graph - or a node of the graph's own, by its name in the nodes
/// menu (`coollab_formats::graph_ui_nodes`). Written `{ "library": <entry>
/// }`, `{ "scene": "<id>" }` or `{ "graph": "Number Input" }`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Placing {
    Library(SceneInLibraryId),
    Scene(SceneId),
    Graph(String),
}

impl From<SceneInLibraryId> for Placing {
    fn from(entry: SceneInLibraryId) -> Self {
        Placing::Library(entry)
    }
}

impl Placing {
    /// What a command's name calls it.
    fn name(&self) -> String {
        match self {
            Placing::Library(entry) => entry.name.clone(),
            Placing::Scene(scene) => format!("scene {scene}"),
            Placing::Graph(name) => name.clone(),
        }
    }

    /// The pins of a UiNode placed from it; `None` when it is gone, or does not
    /// load.
    fn interface<'a>(&self, ctx: &'a CommandContext) -> Option<Cow<'a, Interface>> {
        match self {
            Placing::Library(entry) => ctx
                .library
                .find(entry)
                .map(|entry| Cow::Borrowed(entry.interface().as_ref())),
            Placing::Scene(scene) => ctx.document.interface(*scene).map(Cow::Borrowed),
            Placing::Graph(name) => graph_ui_node(name)?.own_interface()?.ok().map(Cow::Owned),
        }
    }

    /// Unavailable when it is gone.
    fn require(&self, ctx: &CommandContext) -> Availability {
        match (self, self.interface(ctx)) {
            (_, Some(_)) => Availability::Available,
            (Placing::Library(entry), None) => missing_library_entry(entry),
            (Placing::Scene(scene), None) => Availability::Unavailable {
                reason: format!("scene {scene} is no longer in the project"),
            },
            (Placing::Graph(name), None) => Availability::Unavailable {
                reason: format!(
                    "no node of a graph's own is named {name} - the nodes menu's Graph tab lists them"
                ),
            },
        }
    }

    /// The scene a UiNode placed from it runs: the project's copy of a library
    /// entry, copied now if it has none, or the project's own scene. A node
    /// of the graph's own runs none.
    fn scene(&self, ctx: &mut CommandContext) -> Result<SceneId> {
        match self {
            Placing::Library(entry) => ensure_copy(ctx, entry),
            Placing::Scene(scene) => Ok(*scene),
            Placing::Graph(name) => Err(user_error!("{name} is no scene").fix("pick a scene")),
        }
    }
}

/// The UiNode of the graph's own named `name` in the nodes menu.
fn graph_ui_node(name: &str) -> Option<UiNodeKind> {
    graph_ui_nodes()
        .into_iter()
        .find(|(listed, _)| listed == name)
        .map(|(_, kind)| kind)
}

/// What every command that names a library entry answers when it is not there.
fn missing_library_entry(entry_id: &SceneInLibraryId) -> Availability {
    Availability::Unavailable {
        reason: format!(
            "no node named {} in the library - check the file exists under res/Library",
            entry_id.name
        ),
    }
}

/// The project's copy of the library entry at `entry_id`, copied now unless
/// the project already holds one of the same content: a project runs its own
/// copies, never the library's files (`211-Scenes and Library Copies.md`).
fn ensure_copy(ctx: &mut CommandContext, entry_id: &SceneInLibraryId) -> Result<SceneId> {
    let entry = ctx
        .library
        .find(entry_id)
        .with_internal_context(|| format!("copying {}, which the library lacks", entry_id.name))?;
    let version = NewVersion::of_entry(entry);
    if let Some(existing) = ctx.document.existing_copy(&version.origin) {
        return Ok(existing);
    }
    let (id, edits) = ctx.document.add_edits(&entry.id.name, version)?;
    for edit in edits {
        ctx.apply(edit)?;
    }
    Ok(id)
}

/// Adds `scene`, answering its new id.
fn add_format_scene(ctx: &mut CommandContext, scene: PortableScene) -> Result<SceneId> {
    let id = new_scene_id()?;
    ctx.apply(Edit::AddFormatScene { id, scene })?;
    Ok(id)
}

/// What placing `placing` in the graph scene `scene` puts there: a UiNode
/// running the project's copy of a library entry, or a scene of the
/// project, or a UiNode of the graph's own, an Input or an Output declaring
/// an id no other of `scene` declares.
fn placed_node(ctx: &mut CommandContext, placing: &Placing, scene: SceneId) -> Result<UiNodeKind> {
    placing
        .interface(ctx)
        .with_context(|| format!("{} is gone", placing.name()))?;
    if let Placing::Graph(name) = placing {
        let kind = graph_ui_node(name)
            .with_internal_context(|| format!("placing {name}, which no graph holds"))?;
        return Ok(ctx.document.with_slot_id_free_in(scene, kind));
    }
    Ok(UiNodeKind::Scene(SceneNode::new(placing.scene(ctx)?)))
}

/// Adds the UiNodes `nodes` to `scene`, moved by `offset`, with their pin
/// values and the wires between them, under fresh ids - so the same UiNodes can
/// be added twice - sharing the scenes and files the project already holds and
/// adding the others. Returns each UiNode's new id by its old one.
fn add_portable_nodes(
    ctx: &mut CommandContext,
    nodes: PortableNodes,
    scene: SceneId,
    offset: egui::Vec2,
) -> Result<BTreeMap<NodeId, NodeId>> {
    // The files first: the scenes name them.
    let mut assets = BTreeMap::new();
    for (id, portable) in nodes.assets {
        let kept = add_portable_asset(ctx, id, portable)?;
        assets.insert(id, kept);
    }
    let mut scenes = BTreeMap::new();
    for (id, portable) in nodes.scenes {
        let portable =
            portable.with_assets_renamed(|asset| assets.get(&asset).copied().unwrap_or(asset));
        let same_here = ctx
            .document
            .scene(id)
            .is_some_and(|here| here.format_source() == Some(&portable.source));
        let shared = portable
            .origin
            .as_ref()
            .and_then(|origin| ctx.document.existing_copy(origin));
        let kept = match (same_here, shared) {
            (true, _) => id,
            (false, Some(shared)) => shared,
            (false, None) => add_format_scene(ctx, portable)?,
        };
        scenes.insert(id, kept);
    }
    // Shared only when the project holds the same cells: a table edited since
    // it was copied is pasted as a table of its own.
    for (id, portable) in nodes.tables {
        let same_here = ctx
            .document
            .scene(id)
            .is_some_and(|here| here.table() == Some(&portable.table));
        let kept = match same_here {
            true => id,
            false => {
                let new_id = new_scene_id()?;
                ctx.apply(Edit::AddTable {
                    id: new_id,
                    name: portable.name,
                    origin: portable.origin,
                    table: portable.table,
                })?;
                new_id
            }
        };
        scenes.insert(id, kept);
    }

    let mut added = BTreeMap::new();
    for node in nodes.nodes {
        let id = ctx.node_ids.mint();
        added.insert(node.id, id);
        let kind = node
            .kind
            .with_scenes_renamed(|old| scenes.get(&old).copied().unwrap_or(old));
        let kind = ctx.document.with_slot_id_free_in(scene, kind);
        ctx.apply(Edit::AddNode {
            id,
            scene,
            kind,
            pos: node.pos + offset,
        })?;
        for (input, value) in node.pin_values {
            ctx.apply(Edit::SetPinValue {
                id,
                input,
                value: Some(value),
            })?;
        }
        for pin in node.split_pins {
            ctx.apply(Edit::SetSplit {
                id,
                pin,
                split: true,
            })?;
        }
    }
    for wire in nodes.wires {
        let (Some(from), Some(to)) = (added.get(&wire.from.node), added.get(&wire.to.node)) else {
            continue;
        };
        ctx.apply(Edit::AddWire(Wire {
            from: OutPin {
                node: *from,
                ..wire.from
            },
            to: InPin {
                node: *to,
                ..wire.to
            },
        }))?;
    }
    Ok(added)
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
