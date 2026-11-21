//! UiNodes made to leave their project: some UiNodes of a scene with the wires
//! between them, the scenes they run and the files those use, as they are
//! now, with no history, so they carry nothing that was deleted. What the
//! clipboard holds, and with a name, what a `.coollab-scene` file holds
//! (`211-Scenes and Library Copies.md`). Adding them to a project gives every
//! UiNode fresh ids, so the same ones can be added twice.

use super::{
    Asset, AssetFile, AssetId, AuthoredSceneSpec, Document, NodeId, Origin, PinAddress,
    PortableScene, SceneId, UiNodeKind,
};
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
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
    /// A file written before particle scenes holds a node graph.
    #[serde(default = "a_node_graph", alias = "kind")]
    pub spec: AuthoredSceneSpec,
    pub nodes: PortableNodes,
}

fn a_node_graph() -> AuthoredSceneSpec {
    AuthoredSceneSpec::Graph
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNodes {
    pub nodes: Vec<PortableNode>,
    /// Between the UiNodes only.
    pub wires: Vec<Wire<NodeId>>,
    /// The ones the UiNodes run, by the ids they name them by.
    pub scenes: BTreeMap<SceneId, PortableScene>,
    /// The authored tables they run, by the ids they name them by.
    #[serde(default)]
    pub tables: BTreeMap<SceneId, PortableTable>,
    /// The files those scenes use.
    pub assets: BTreeMap<AssetId, PortableAsset>,
}

/// An authored table as it travels, its cells with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableTable {
    pub name: String,
    pub origin: Option<Origin>,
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
    pub kind: UiNodeKind,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
    #[serde(default)]
    pub split_pins: BTreeSet<PinAddress>,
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
            nodes: PortableNodes::of(document, &nodes, folder),
        })
    }
}

impl PortableNodes {
    /// The UiNodes `nodes` of `document` - those still in it - with the wires
    /// between them, hidden ones included. The files they use are in the
    /// project at `folder`.
    pub fn of(document: &Document, nodes: &BTreeSet<NodeId>, folder: Option<&Path>) -> Self {
        let portable: Vec<PortableNode> = nodes
            .iter()
            .filter_map(|id| {
                let node = document.node(*id)?;
                Some(PortableNode {
                    id: *id,
                    kind: node.payload.kind.clone(),
                    pos: node.pos,
                    pin_values: node.payload.pin_values.clone(),
                    split_pins: node.payload.split_pins.clone(),
                })
            })
            .collect();
        let wires = portable
            .iter()
            .filter_map(|node| document.scene_of(node.id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|scene| document.scene(scene)?.graph_source())
            .flat_map(|scene| scene.stored_wires.iter().copied())
            .filter(|wire| nodes.contains(&wire.from.node) && nodes.contains(&wire.to.node))
            .collect();
        // TODO(Editor) a graph scene a UiNode places travels with nothing of
        // it: pasted into another project, the UiNode places a scene that
        // project lacks.
        let scenes: BTreeSet<SceneId> = portable
            .iter()
            .flat_map(|node| node.kind.entries())
            .collect();
        let format_scenes = scenes
            .iter()
            .filter_map(|id| {
                let scene = document.scene(*id)?;
                let portable = PortableScene {
                    name: scene.name.clone(),
                    origin: scene.origin.clone(),
                    source: scene.copy_source()?.clone(),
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
                    AssetFile::Stored { .. } => folder.map(|folder| folder.join(asset.path(id))),
                    // Found where the link says, from the project it is added to.
                    AssetFile::Linked { .. } => None,
                };
                Some((id, PortableAsset { asset, file }))
            })
            .collect();
        Self {
            nodes: portable,
            wires,
            scenes: format_scenes,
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

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::particles::Dimension;

    /// A file written before particle scenes holds a node graph, and one
    /// written before its spec was named so says it under `kind`.
    #[test]
    fn older_scene_files_read_as_they_were_written() {
        let read = |spec: &str| {
            let text = format!(
                r#"{{"name": "A", {spec} "nodes": {{"nodes": [], "wires": [], "scenes": {{}}, "assets": {{}}}}}}"#
            );
            serde_json::from_str::<SceneFile>(&text).unwrap().spec
        };
        assert_eq!(read(""), AuthoredSceneSpec::Graph);
        let particles = AuthoredSceneSpec::Particles {
            dimension: Dimension::Two,
        };
        let older = read(r#""kind": {"kind": "particles", "dimension": "two"},"#);
        assert_eq!(older, particles);
    }
}
