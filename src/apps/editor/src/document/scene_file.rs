//! UiNodes made to leave their project: some UiNodes of a scene with the wires
//! between them, the scenes they run and the files those use, as they are
//! now, with no history, so they carry nothing that was deleted. What the
//! clipboard holds, and with a name, what a `.coollab-scene` file holds
//! (`211-Scenes and Library Copies.md`). Adding them to a project gives every
//! UiNode fresh ids, so the same ones can be added twice.

use super::{
    Asset, AssetFile, AssetId, AuthoredSceneSpec, Document, HolderId, NodeId, Origin, PinAddress,
    PortableScene, QualityTrade, SceneId, StoredKind, input_id,
};
use crate::document::Owner;
use compiler::particles::ParticleFilter;
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, Wire};
use persistence::Migration;
use scene_format::EntryMetadata;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{Conversion, ResolutionScale, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use table::AuthoredTable;
use utils::{OptionExt, Result, internal_error, unsupported_error, user_error};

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
    /// What placed it beside the others (`Owner`): the input it feeds, nested in it once added
    /// to a project, or the wire it is routed through, which a paste maps to its copy's.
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
        // TODO(Switcher) export a Switcher scene, its clips and layers with it.
        if projected.switcher_source().is_some() {
            return Err(unsupported_error!(
                "exporting a Switcher scene to a file is not supported yet"
            ));
        }
        let (Some(graph), Some(spec)) = (projected.graph_source(), projected.authored_spec())
        else {
            return Err(internal_error!(
                "exporting scene {scene}, which is not an authored scene"
            ));
        };
        // Its renderer goes with it; the steps of its wires' bridges go with their wires.
        let renderer = graph.renderer().map(|(id, _)| id);
        let nodes: BTreeSet<NodeId> = (graph.graph.nodes().map(|(id, _)| id))
            .chain(renderer)
            .collect();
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
    /// The UiNodes `nodes` of `document` - those still in it -, and the placements its graph holds
    /// off its canvas among them, with the wires between them. The steps of the bridges of those
    /// wires go with them. Each placement held off the canvas goes as a UiNode of its own, owned by
    /// the scene or the wire holding it, and each placement nested in an input of one of them as a
    /// UiNode of its own, owned by the placement whose input it feeds, with a wire into that input,
    /// as a document of format 14 or older stored them. The files they use are in the project at
    /// `folder`.
    pub fn of(document: &Document, nodes: &BTreeSet<NodeId>, folder: Option<&Path>) -> Self {
        let mut nodes = nodes.clone();
        for node in nodes.clone() {
            let steps =
                (document.bridge_steps_into(node).into_iter()).filter_map(|(wire, step)| {
                    (document.wire_into(wire))
                        .is_some_and(|wire| nodes.contains(&wire.from.node))
                        .then_some(step)
                });
            nodes.extend(steps.collect::<Vec<_>>());
        }
        let nodes = &nodes;
        let mut portable: Vec<PortableNode> = nodes
            .iter()
            .filter_map(|id| {
                let Some(node) = document.node(*id) else {
                    return held_portable(document, *id);
                };
                Some(PortableNode {
                    id: *id,
                    kind: node.payload.node.kind.to_stored(),
                    pos: node.pos,
                    slot_values: node.payload.node.slot_values().clone(),
                    split_pins: node.payload.node.split_pins.clone(),
                    tables: node.payload.node.tables().clone(),
                    enabled: node.payload.node.enabled,
                    filter: node.payload.node.filter.clone(),
                    owner: None,
                    values_set_by_owner: node.payload.node.values_set_by_owner().clone(),
                    quality: node.payload.node.quality(),
                })
            })
            .collect();
        let with_nested: BTreeSet<NodeId> = (nodes.iter())
            .flat_map(|node| document.nested_in(*node))
            .filter_map(HolderId::node)
            .collect();
        let mut nesting_wires = Vec::new();
        for &nested_id in &with_nested {
            let (Some(at), Some(placed)) =
                (document.nested_at(nested_id), document.placement(nested_id))
            else {
                continue;
            };
            // A graph's are nested in its UiNodes.
            let Some(holder) = at.holder.node() else {
                continue;
            };
            let pos = (document.shown_as(nested_id))
                .and_then(|holder| document.node(holder))
                .map_or(Pos2::ZERO, |it| it.pos);
            {
                let nested = nested_id;
                let placement = placed.placement;
                portable.push(PortableNode {
                    id: nested,
                    kind: StoredKind::Placement(placement.placed.clone()),
                    pos,
                    slot_values: placement.values.values.slot_values.clone(),
                    split_pins: BTreeSet::new(),
                    tables: placement.values.values.tables.clone(),
                    enabled: true,
                    filter: ParticleFilter::default(),
                    owner: Some(Owner::Input {
                        node: holder,
                        input: at.input.clone(),
                    }),
                    values_set_by_owner: placement.values_set_by_owner.clone(),
                    quality: placement.quality,
                });
                let to = InPin {
                    node: holder,
                    input: input_id(at.input.as_str()),
                };
                // Its scene or its holder still being read, the output it was wired from, if
                // any: without a wire, it is pasted as a UiNode of its own.
                let output = (document.nested_output(nested).ok()).or(at.chosen_output);
                // One alone, its holder left out, feeds no input of the others.
                if let Some(output) = output
                    && with_nested.contains(&holder)
                {
                    let from = OutPin {
                        node: nested,
                        output,
                    };
                    nesting_wires.push(PortableWire {
                        wire: Wire { from, to },
                        conversion: None,
                    });
                }
            }
        }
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
            .chain(nesting_wires)
            .collect();
        // TODO(Editor) an authored scene a UiNode places travels with nothing of
        // it: pasted into another project, the UiNode places a scene that
        // project lacks.
        // What their entries depend on travels with them - the default functions their inputs
        // place, the modules their code imports - hidden copies too.
        let scenes: BTreeSet<SceneId> =
            document.with_dependencies(portable.iter().filter_map(|node| node.kind.placed_entry()));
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

/// The placement `id` its graph holds off its canvas, as a UiNode of its own owned by what holds
/// it, where the UiNode a wire's bridge goes into is; `None` for any other.
fn held_portable(document: &Document, id: NodeId) -> Option<PortableNode> {
    let graph = document.graph_source_of(id)?;
    let held = graph.held(id)?;
    let owner = Owner::Held(graph.held_by_slot(held.held_by)?);
    let pos = (owner.node())
        .and_then(|node| document.node(node))
        .map_or(Pos2::ZERO, |node| node.pos);
    let placement = &held.placement;
    Some(PortableNode {
        id,
        kind: StoredKind::Placement(placement.placed.clone()),
        pos,
        slot_values: placement.values.values.slot_values.clone(),
        split_pins: BTreeSet::new(),
        tables: placement.values.values.tables.clone(),
        enabled: true,
        filter: ParticleFilter::default(),
        owner: Some(owner),
        values_set_by_owner: placement.values_set_by_owner.clone(),
        quality: placement.quality,
    })
}
