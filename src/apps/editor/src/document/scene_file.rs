//! Nodes made to leave their project: some nodes of a scene with the wires
//! between them and the library copies they run, as they are now, with no
//! history, so they carry nothing that was deleted. What the clipboard holds,
//! and with a name, what a `.coollab-scene` file holds
//! (`211-Scenes and Library Copies.md`). Adding them to a project gives every
//! node fresh ids, so the same ones can be added twice.

use super::{AuthoredNode, Document, LibraryCopy, NodeId, SceneId};
use egui::{Pos2, Rect};
use egui_noodle::{InputId, Wire};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result};
use values::prelude::Value;

pub const SCENE_FILE_EXTENSION: &str = "coollab-scene";
pub const SCENE_FILE_MIGRATIONS: &[Migration] = &[];

/// What marks the clipboard's text as Coollab nodes.
const CLIPBOARD_FORMAT: &str = "coollab-nodes";
const CLIPBOARD_MIGRATIONS: &[Migration] = &[];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneFile {
    pub name: String,
    pub nodes: PortableNodes,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNodes {
    pub nodes: Vec<PortableNode>,
    /// Between the nodes only.
    pub wires: Vec<Wire<NodeId>>,
    /// The ones the nodes run, by the ids they name them by.
    pub copies: BTreeMap<SceneId, LibraryCopy>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNode {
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
        let nodes: BTreeSet<NodeId> = projected.graph.nodes().map(|(id, _)| id).collect();
        Ok(Self {
            name: projected.name.clone(),
            nodes: PortableNodes::of(document, &nodes),
        })
    }
}

impl PortableNodes {
    /// `nodes` of `document` - those still in it - with the wires between
    /// them, hidden ones included.
    pub fn of(document: &Document, nodes: &BTreeSet<NodeId>) -> Self {
        let portable: Vec<PortableNode> = nodes
            .iter()
            .filter_map(|id| {
                let node = document.node(*id)?;
                Some(PortableNode {
                    id: *id,
                    authored: node.payload.authored.clone(),
                    pos: node.pos,
                    pin_values: node.payload.pin_values.clone(),
                })
            })
            .collect();
        let wires = portable
            .iter()
            .filter_map(|node| document.scene_of(node.id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|scene| document.scenes.get(&scene))
            .flat_map(|scene| scene.stored_wires.iter().copied())
            .filter(|wire| nodes.contains(&wire.from.node) && nodes.contains(&wire.to.node))
            .collect();
        let copies = portable
            .iter()
            .flat_map(|node| node.authored.scenes())
            .filter_map(|id| Some((id, document.copies.get(&id)?.clone())))
            .collect();
        Self {
            nodes: portable,
            wires,
            copies,
        }
    }

    /// What the clipboard holds of them: text, marked as Coollab nodes.
    pub fn to_clipboard_text(&self) -> Result<String> {
        persistence::encode_marked(CLIPBOARD_FORMAT, CLIPBOARD_MIGRATIONS, self)
    }

    /// The nodes `text` holds; a user error for any other text.
    pub fn from_clipboard_text(text: &str) -> Result<Self> {
        persistence::decode_marked(text, CLIPBOARD_FORMAT, CLIPBOARD_MIGRATIONS).map_err(|error| {
            error
                .context("the clipboard holds no Coollab nodes")
                .fix("copy nodes in Coollab first")
        })
    }

    /// Where their top-left corner is: the smallest position of all.
    pub fn top_left(&self) -> Option<Pos2> {
        self.nodes
            .iter()
            .map(|node| node.pos)
            .reduce(|a, b| a.min(b))
    }

    /// The box around their positions, or around their drawn rects where
    /// `rect_of` knows them.
    pub fn bounds(&self, rect_of: impl Fn(NodeId) -> Option<Rect>) -> Option<Rect> {
        self.nodes
            .iter()
            .map(|node| rect_of(node.id).unwrap_or(Rect::from_min_size(node.pos, egui::Vec2::ZERO)))
            .reduce(|a, b| a.union(b))
    }
}
