//! UiNodes made to leave their project: some UiNodes of a scene with the wires
//! between them, the scenes they run and the files those use, as they are
//! now, with no history, so they carry nothing that was deleted. What the
//! clipboard holds, and with a name, what a `.coollab-scene` file holds
//! (`211-Scenes and Library Copies.md`). Adding them to a project gives every
//! UiNode fresh ids, so the same ones can be added twice.

use super::{
    Asset, AssetFile, AssetId, AuthoredSceneSpec, Document, NodeId, Origin, PinAddress,
    PortableScene, QualityTrade, SceneId, StoredKind,
};
use compiler::particles::ParticleFilter;
use coollab_formats::ui_graph::Owner;
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use persistence::Migration;
use scene_format::EntryMetadata;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{Conversion, ResolutionScale, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use table::AuthoredTable;
use utils::{OptionExt, Result, internal_error, user_error};

pub const SCENE_FILE_EXTENSION: &str = "coollab-scene";
pub const SCENE_FILE_MIGRATIONS: &[Migration] = &[];

/// What marks the clipboard's text as Coollab UiNodes.
const CLIPBOARD_FORMAT: &str = "coollab-nodes";
const CLIPBOARD_MIGRATIONS: &[Migration] = &[];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneFile {
    pub name: String,
    pub spec: AuthoredSceneSpec,
    /// What it renders at, times its render size (`UiGraph::resolution_scale`).
    pub resolution_scale: ResolutionScale,
    pub metadata: EntryMetadata,
    pub nodes: PortableNodes,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNodes {
    pub nodes: Vec<PortableNode>,
    /// Between the UiNodes only.
    pub wires: Vec<PortableWire>,
    /// The ones the UiNodes run, by the ids they name them by.
    pub scenes: BTreeMap<SceneId, PortableScene>,
    /// The authored tables they run, by the ids they name them by.
    pub tables: BTreeMap<SceneId, PortableTable>,
    /// The files those scenes use.
    pub assets: BTreeMap<AssetId, PortableAsset>,
}

/// A wire between the UiNodes, with the conversion chosen on it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableWire {
    pub wire: Wire<NodeId>,
    pub conversion: Option<Conversion>,
}

/// An authored table as it travels, its cells with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableTable {
    pub name: String,
    pub origin: Option<Origin>,
    pub metadata: EntryMetadata,
    pub table: AuthoredTable,
}

/// A file the scenes use, and where it is in the project it comes from: a
/// project they are added to copies it in from there.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableAsset {
    pub asset: Asset,
    /// `None` once the file is in the project already - unpacked from a
    /// `.coollab-scene` - and for a link.
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNode {
    pub id: NodeId,
    pub kind: StoredKind,
    pub pos: Pos2,
    #[serde(rename = "pin_values")]
    pub slot_values: BTreeMap<InputId, Value>,
    pub split_pins: BTreeSet<PinAddress>,
    /// The tables it holds for its unwired Table inputs (`UiNode::tables`).
    pub tables: BTreeMap<SlotPath, AuthoredTable>,
    pub enabled: bool,
    /// Its sources by the ids of the UiNodes beside it, which a paste maps to their copies.
    pub filter: ParticleFilter<NodeId>,
    /// What placed it beside the others (`ui_graph::UiNode::owner`): the input it feeds, or the
    /// wire it is routed through, which a paste maps to its copy's.
    pub owner: Option<Owner>,
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    pub quality: QualityTrade,
}

impl SceneFile {
    /// The scene `scene` of `document`, its hidden wires included. Its files
    /// are in the project at `folder`.
    pub fn of(document: &Document, scene: SceneId, folder: Option<&Path>) -> Result<Self> {
        let projected = document
            .scene(scene)
            .with_internal_context(|| format!("exporting scene {scene}, which is not there"))?;
        let (Some(graph), Some(spec)) = (projected.graph_source(), projected.authored_spec())
        else {
            return Err(internal_error!(
                "exporting scene {scene}, which is not an authored scene"
            ));
        };
        let nodes: BTreeSet<NodeId> = graph.graph.nodes().map(|(id, _)| id).collect();
        Ok(Self {
            name: projected.name.clone(),
            spec,
            resolution_scale: graph.resolution_scale,
            metadata: projected.metadata.clone(),
            nodes: PortableNodes::of(document, &nodes, folder),
        })
    }
}

impl PortableNodes {
    /// The UiNodes `nodes` of `document` - those still in it - and those they own, with the wires
    /// between them, hidden ones included. The files they use are in the project at `folder`.
    pub fn of(document: &Document, nodes: &BTreeSet<NodeId>, folder: Option<&Path>) -> Self {
        let mut nodes = nodes.clone();
        for node in nodes.clone() {
            nodes.extend(document.owned_descendants(node));
        }
        let nodes = &nodes;
        let portable: Vec<PortableNode> = nodes
            .iter()
            .filter_map(|id| {
                let node = document.node(*id)?;
                Some(PortableNode {
                    id: *id,
                    kind: node.payload.kind.to_stored(),
                    pos: node.pos,
                    slot_values: node.payload.slot_values().clone(),
                    split_pins: node.payload.split_pins.clone(),
                    tables: node.payload.tables().clone(),
                    enabled: node.payload.enabled,
                    filter: node.payload.filter.clone(),
                    owner: node.payload.owner.clone(),
                    values_set_by_owner: node.payload.values_set_by_owner().clone(),
                    quality: node.payload.quality(),
                })
            })
            .collect();
        let wires = portable
            .iter()
            .filter_map(|node| document.scene_of(node.id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|scene| document.scene(scene)?.graph_source())
            .flat_map(super::GraphSource::held_wires)
            .filter(|wire| nodes.contains(&wire.from.node) && nodes.contains(&wire.to.node))
            .map(|wire| PortableWire {
                wire,
                conversion: document.wire_conversion(wire.to).cloned(),
            })
            .collect();
        // TODO(Editor) an authored scene a UiNode places travels with nothing of
        // it: pasted into another project, the UiNode places a scene that
        // project lacks.
        // What their entries depend on travels with them - the default functions their inputs
        // place, the modules their code imports - hidden copies too.
        let scenes: BTreeSet<SceneId> = document.with_dependencies(
            portable
                .iter()
                .flat_map(|node| node.kind.unplaced().entries()),
        );
        let copies = scenes
            .iter()
            .filter_map(|id| {
                let scene = document.scene(*id)?;
                let portable = PortableScene {
                    name: scene.name.clone(),
                    origin: scene.origin.clone(),
                    metadata: scene.metadata.clone(),
                    source: scene.copy_source()?.clone(),
                    dependencies: scene.dependencies.clone(),
                };
                Some((*id, portable))
            })
            .collect();
        let tables = scenes
            .iter()
            .filter_map(|id| {
                let scene = document.scene(*id)?;
                let portable = PortableTable {
                    name: scene.name.clone(),
                    origin: scene.origin.clone(),
                    metadata: scene.metadata.clone(),
                    table: scene.table()?.clone(),
                };
                Some((*id, portable))
            })
            .collect();
        let assets = scenes
            .iter()
            .flat_map(|scene| document.assets_of(*scene))
            .filter_map(|id| {
                let asset = document.assets.get(&id)?.clone();
                let file = match asset.file {
                    AssetFile::Stored { .. } => folder.map(|folder| asset.path_in(folder, id)),
                    // Found where the link says, from the project it is added to.
                    AssetFile::Linked { .. } => None,
                };
                Some((id, PortableAsset { asset, file }))
            })
            .collect();
        Self {
            nodes: portable,
            wires,
            scenes: copies,
            tables,
            assets,
        }
    }

    /// What the clipboard holds of them: text, marked as Coollab UiNodes.
    pub fn to_clipboard_text(&self) -> Result<String> {
        persistence::encode_marked(CLIPBOARD_FORMAT, CLIPBOARD_MIGRATIONS, self)
    }

    /// The UiNodes `text` holds; a user error for any other text.
    pub fn from_clipboard_text(text: &str) -> Result<Self> {
        persistence::decode_marked(text, CLIPBOARD_FORMAT, CLIPBOARD_MIGRATIONS)?.ok_or_else(|| {
            user_error!("the clipboard holds no Coollab nodes").fix("copy nodes in Coollab first")
        })
    }

    /// Where their top-left corner is: the smallest position of all.
    pub fn top_left(&self) -> Option<Pos2> {
        self.nodes
            .iter()
            .map(|node| node.pos)
            .reduce(|a, b| a.min(b))
    }
}
