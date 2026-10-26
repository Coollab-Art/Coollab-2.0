//! A scene on its own, outside any project: what a `.coollab-scene` file
//! holds - the scene's nodes and wires, and the library copies they run - as
//! it is now, with no history, so it carries nothing that was deleted from it
//! (`211-Scenes and Library Copies.md`). Adding one to a project gives every
//! node and scene fresh ids, so the same file can be added twice.

use super::{AuthoredNode, Document, LibraryCopy, NodeId, SceneId};
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utils::{OptionExt, Result};
use values::prelude::Value;

pub const SCENE_FILE_EXTENSION: &str = "coollab-scene";
pub const SCENE_FILE_MIGRATIONS: &[Migration] = &[];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneFile {
    pub name: String,
    pub nodes: Vec<SceneFileNode>,
    pub wires: Vec<Wire<NodeId>>,
    /// The ones its nodes run, by the ids they name them by.
    pub copies: BTreeMap<SceneId, LibraryCopy>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneFileNode {
    pub id: NodeId,
    pub authored: AuthoredNode,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
}

impl SceneFile {
    /// The scene `scene` of `document`, its hidden wires included.
    pub fn of(document: &Document, scene: SceneId) -> Result<Self> {
        let projected = document
            .scenes
            .get(&scene)
            .with_internal_context(|| format!("exporting scene {scene}, which is not there"))?;
        let nodes: Vec<SceneFileNode> = projected
            .graph
            .nodes()
            .map(|(id, node)| SceneFileNode {
                id,
                authored: node.payload.authored.clone(),
                pos: node.pos,
                pin_values: node.payload.pin_values.clone(),
            })
            .collect();
        let copies = nodes
            .iter()
            .flat_map(|node| node.authored.scenes())
            .filter_map(|id| Some((id, document.copies.get(&id)?.clone())))
            .collect();
        Ok(Self {
            name: projected.name.clone(),
            nodes,
            wires: projected.stored_wires.iter().copied().collect(),
            copies,
        })
    }
}
