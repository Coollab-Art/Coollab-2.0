//! One module per command group, one file per command, so a command's Rust
//! path spells its id: `history.end_entry` is `commands::history::EndEntry`.
//! Always written that way at the call site - `AddNode` is both a command
//! and an edit, and the path is what tells them apart. See
//! `184-Command Ids and Groups.md`.

pub mod asset;
pub mod canvas;
pub mod commands_registry;
pub mod debug_options;
pub mod document;
pub mod errors;
pub mod feedback;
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
pub mod project;
pub mod render;
pub mod scene;
pub mod switcher;
pub mod tasks;
pub mod user_settings;
pub mod window;

use crate::command::{Availability, Command, CommandContext};
use crate::document::{
    AssetFile, AssetId, AuthoredNode, Edit, IsfScene, NodeId, Origin, PortableNodes, SceneId,
    SceneNode,
};
use crate::node_graph::SwitcherNode;
use compiler_frontend::scene_library::{LibraryEntryId, NodeConfig, NodeDefinition};
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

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
        Box::new(scene::UpdateAllFromOrigin),
        Box::new(scene::ExportDialog),
        Box::new(scene::ImportDialog),
        Box::new(project::OpenDialog),
        Box::new(project::SaveAsDialog),
        Box::new(preview::Recompile),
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

/// Available only while every node named is in the document.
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

/// The open project's folder: where its files are.
fn project_folder<'a>(ctx: &'a CommandContext) -> Option<&'a std::path::Path> {
    ctx.projects
        .current
        .as_ref()
        .map(|project| project.folder())
}

/// Available only while `scene` is in the document.
fn require_scene(ctx: &CommandContext, scene: SceneId) -> Availability {
    match ctx.document.scene(scene) {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: format!("scene {scene} is no longer in the project"),
        },
    }
}

/// What a node is placed from: an entry of the library, which the project
/// copies first, or a scene the project holds - one the user imported.
/// Written as the entry's id, or as `{ "scene": id }`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Placing {
    Library(LibraryEntryId),
    Project { scene: SceneId },
}

impl From<LibraryEntryId> for Placing {
    fn from(entry: LibraryEntryId) -> Self {
        Placing::Library(entry)
    }
}

impl Placing {
    /// What a command's name calls it.
    fn name(&self) -> String {
        match self {
            Placing::Library(entry) => entry.name.clone(),
            Placing::Project { scene } => format!("scene {scene}"),
        }
    }

    /// What a node placed from it runs; `None` when it is gone.
    fn definition<'a>(&self, ctx: &'a CommandContext) -> Option<&'a NodeDefinition> {
        match self {
            Placing::Library(entry) => ctx.library.find(entry).map(|entry| &entry.definition),
            Placing::Project { scene } => ctx.document.definition(*scene),
        }
    }

    /// Unavailable when it is gone.
    fn require(&self, ctx: &CommandContext) -> Availability {
        match (self, self.definition(ctx)) {
            (_, Some(_)) => Availability::Available,
            (Placing::Library(entry), None) => missing_definition(entry),
            (Placing::Project { scene }, None) => Availability::Unavailable {
                reason: format!("scene {scene} is no longer in the project"),
            },
        }
    }

    /// The scene a node placed from it runs: the project's copy of a library
    /// entry, copied now if it has none, or the project's own scene.
    fn scene(&self, ctx: &mut CommandContext) -> Result<SceneId> {
        match self {
            Placing::Library(entry) => ensure_copy(ctx, entry),
            Placing::Project { scene } => Ok(*scene),
        }
    }
}

/// What every command that names a library node answers when it is not there.
fn missing_definition(definition: &LibraryEntryId) -> Availability {
    Availability::Unavailable {
        reason: format!(
            "no node named {} in the library - check the file exists under res/Nodes",
            definition.name
        ),
    }
}

/// The project's copy of the library entry at `definition`, copied now unless
/// the project already holds one of the same content: a project runs its own
/// copies, never the library's files (`211-Scenes and Library Copies.md`).
fn ensure_copy(ctx: &mut CommandContext, definition: &LibraryEntryId) -> Result<SceneId> {
    let entry = ctx.library.find(definition).with_internal_context(|| {
        format!("copying {}, which the library lacks", definition.name)
    })?;
    let origin = Origin::of(entry).with_internal_context(|| {
        format!("{} is a builtin, which is never copied", definition.name)
    })?;
    if let Some(existing) = ctx.document.existing_copy(&origin) {
        return Ok(existing);
    }
    if let Some((image, edits)) = ctx.document.image_copy_of(entry)? {
        for edit in edits {
            ctx.apply(edit)?;
        }
        let id = SceneId::new()?;
        ctx.apply(Edit::AddImage { id, scene: image })?;
        return Ok(id);
    }
    let (copy, edits) = ctx
        .document
        .copy_of(entry, None)?
        .internal_context("a library entry with an origin is neither an image nor an ISF")?;
    for edit in edits {
        ctx.apply(edit)?;
    }
    adopt_copy(ctx, copy)
}

/// The project's copy of the same content as `copy`, else `copy` added.
fn adopt_copy(ctx: &mut CommandContext, copy: IsfScene) -> Result<SceneId> {
    if let Some(existing) = ctx.document.existing_copy(&copy.origin) {
        return Ok(existing);
    }
    let id = SceneId::new()?;
    ctx.apply(Edit::AddIsf { id, copy })?;
    Ok(id)
}

/// What placing the library entry at `definition` puts in the graph: a node
/// running the project's copy of it, or for a builtin, the builtin. The one
/// place the mapping lives - a definition whose default needs structural
/// state authored needs a node that can hold it.
fn placed_node(ctx: &mut CommandContext, placing: &Placing) -> Result<AuthoredNode> {
    let config = placing
        .definition(ctx)
        .with_context(|| format!("{} is gone", placing.name()))?
        .default_config
        .clone();
    Ok(match config {
        NodeConfig::Plain(()) => AuthoredNode::Scene(SceneNode {
            scene: placing.scene(ctx)?,
        }),
        NodeConfig::Switcher { .. } => AuthoredNode::Switcher(SwitcherNode::new()),
    })
}

/// Adds `nodes` to `scene`, moved by `offset`, with their pin values and the
/// wires between them, under fresh ids - so the same nodes can be added twice -
/// sharing the library copies the project already holds and adding the
/// others. Returns each node's new id by its old one.
fn add_portable_nodes(
    ctx: &mut CommandContext,
    nodes: PortableNodes,
    scene: SceneId,
    offset: egui::Vec2,
) -> Result<BTreeMap<NodeId, NodeId>> {
    // The files first: the scenes name them.
    let mut assets = BTreeMap::new();
    for (id, portable) in nodes.assets {
        let shared = portable
            .asset
            .content_hash
            .and_then(|content_hash| ctx.document.asset_holding(content_hash));
        let kept = match (ctx.document.asset(id), shared) {
            // From this project.
            (Some(_), _) => id,
            (None, Some(shared)) => shared,
            (None, None) => {
                let mut asset = portable.asset;
                match &mut asset.file {
                    // Copied in from the project it comes from
                    // (`project::CopyAssetFiles`).
                    // TODO(Assets) that project's file becomes its origin,
                    // what its updates are then read from: remember the
                    // file's own origin apart from where to copy it from.
                    AssetFile::Stored { .. } => {
                        if let Some(file) = portable.file {
                            asset.origin = Some(file);
                        }
                    }
                    // Relative to the other project's folder.
                    AssetFile::Linked { relative, absolute } => *relative = absolute.clone(),
                }
                ctx.apply(Edit::AddAsset { id, asset })?;
                id
            }
        };
        assets.insert(id, kept);
    }
    let rename_asset = |id: AssetId| assets.get(&id).copied().unwrap_or(id);

    let mut isfs = BTreeMap::new();
    for (id, mut copy) in nodes.isfs {
        for asset in copy.imported.values_mut() {
            *asset = rename_asset(*asset);
        }
        let copied = adopt_copy(ctx, copy)?;
        isfs.insert(id, copied);
    }
    for (id, mut image) in nodes.images {
        image.asset = rename_asset(image.asset);
        let existing = match &image.origin {
            _ if ctx.document.definition(id).is_some() => Some(id),
            Some(origin) => ctx.document.existing_copy(origin),
            None => None,
        };
        let kept = match existing {
            Some(existing) => existing,
            None => {
                let new_id = SceneId::new()?;
                ctx.apply(Edit::AddImage {
                    id: new_id,
                    scene: image,
                })?;
                new_id
            }
        };
        isfs.insert(id, kept);
    }

    let mut added = BTreeMap::new();
    for node in nodes.nodes {
        let id = ctx.node_ids.mint();
        added.insert(node.id, id);
        let authored = node
            .authored
            .with_scenes_renamed(|old| isfs.get(&old).copied().unwrap_or(old));
        ctx.apply(Edit::AddNode {
            id,
            scene,
            authored,
            pos: node.pos + offset,
        })?;
        for (input, value) in node.pin_values {
            ctx.apply(Edit::SetPinValue {
                id,
                input,
                value: Some(value),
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
