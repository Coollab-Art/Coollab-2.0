//! How the document is laid out in its `LoroDoc`: a map of scenes keyed by
//! id, each holding its name, its place among the others, and - created with
//! the scene, so two peers' first nodes in it can't overwrite each other - a
//! map of nodes keyed by id and a map of wires keyed by the input they plug
//! into, which holds one. A node is a map of what was authored, its position
//! and, created with it, a map of its pin values. Each scene is contained: it
//! is exported, deleted and undone as one subtree. Next to the scenes, a map
//! of the assets - the files they use - keyed by id. See `207-Project
//! Document and Sync.md`, `208-Project Assets.md` and `211-Scenes and Library
//! Copies.md`.

use super::{Asset, AssetId, AuthoredNode, ImageScene, IsfScene, NodeId, Origin, SceneId};
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{Container, Frontiers, LoroDoc, LoroMap, LoroValue, PeerID, ValueOrContainer};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error};
use values::prelude::Value;

const SCENES: &str = "scenes";
const NAME: &str = "name";
const ORDER: &str = "order";
const KIND: &str = "kind";
const GRAPH: &str = "graph";
const ISF: &str = "isf";
const SOURCE: &str = "source";
const ORIGIN: &str = "origin";
const NODES: &str = "nodes";
const WIRES: &str = "wires";
const AUTHORED: &str = "authored";
const POS: &str = "pos";
const PIN_VALUES: &str = "pin_values";
const IMAGE: &str = "image";
const ASSET: &str = "asset";
const ASSETS: &str = "assets";
const FILE: &str = "file";
const REVISION: &str = "revision";
const CONTENT_HASH: &str = "content_hash";
const VERTEX_SHADER: &str = "vertex_shader";
const IMPORTED: &str = "imported";
const TAGS: &str = "tags";
const FOLLOWS_ORIGIN: &str = "follows_origin";

/// A scene as the document holds it, its nodes unparsed: comparing one with
/// what was projected last tells whether it changed, without parsing it.
pub(super) struct StoredScene {
    pub name: String,
    /// Where it sits among the scenes: they are listed by increasing order.
    pub order: f64,
    pub nodes: BTreeMap<NodeId, serde_json::Value>,
    /// Those whose nodes are gone included, for the caller to leave out.
    pub wires: BTreeSet<Wire<NodeId>>,
}

/// Every kind of scene's fields, those of the other kinds left empty.
#[derive(Deserialize)]
struct SceneFields {
    name: String,
    kind: String,
    #[serde(default)]
    order: f64,
    #[serde(default)]
    nodes: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    wires: BTreeMap<String, WireSource>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(default)]
    asset: Option<AssetId>,
    #[serde(default)]
    vertex_shader: Option<String>,
    #[serde(default)]
    imported: BTreeMap<String, AssetId>,
    #[serde(default)]
    tags: BTreeMap<String, bool>,
    #[serde(default)]
    follows_origin: bool,
}

/// Every scene the document holds, by kind.
pub(super) struct StoredScenes {
    /// Those the user authors.
    pub graphs: BTreeMap<SceneId, StoredScene>,
    pub isfs: BTreeMap<SceneId, IsfScene>,
    pub images: BTreeMap<SceneId, ImageScene>,
    /// Of every kind.
    pub tags: BTreeMap<SceneId, BTreeSet<String>>,
    /// Those updated as soon as what they came from changes.
    pub follow_origin: BTreeSet<SceneId>,
}

/// A node as the document holds it.
#[derive(Deserialize)]
pub(super) struct StoredNode {
    pub authored: AuthoredNode,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
}

/// Where a wire comes from. Ids are written as decimal strings: an id is a
/// 64-bit hash, which a Loro integer (signed) can't hold.
#[derive(Serialize, Deserialize)]
struct WireSource {
    node: String,
    output: String,
}

pub(super) fn insert_scene(doc: &LoroDoc, id: SceneId, name: &str, order: f64) -> Result<()> {
    let scene = new_scene(doc, id, name, GRAPH)?;
    scene
        .insert(ORDER, order)
        .internal_context("could not write a scene")?;
    for child in [NODES, WIRES] {
        scene
            .insert_container(child, LoroMap::new())
            .internal_context("could not write a scene")?;
    }
    Ok(())
}

/// A library entry's copy, as a scene of its own: its nodes name it.
pub(super) fn insert_isf(doc: &LoroDoc, id: SceneId, isf: &IsfScene) -> Result<()> {
    write_isf(&new_scene(doc, id, &isf.name, ISF)?, isf)
}

/// A scene of `kind`, its tags made with it, so two peers' first tags on it
/// can't overwrite each other.
fn new_scene(doc: &LoroDoc, id: SceneId, name: &str, kind: &str) -> Result<LoroMap> {
    let scene = doc
        .get_map(SCENES)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a scene to the document")?;
    scene
        .insert(NAME, name)
        .and_then(|()| scene.insert(KIND, kind))
        .internal_context("could not write a scene")?;
    scene
        .insert_container(TAGS, LoroMap::new())
        .internal_context("could not write a scene")?;
    Ok(scene)
}

pub(super) fn set_follows_origin(doc: &LoroDoc, id: SceneId, follows: bool) -> Result<()> {
    scene(doc, id)?
        .insert(FOLLOWS_ORIGIN, follows)
        .internal_context("could not write whether a scene follows its origin")
}

/// Puts the scene under exactly `tags`.
pub(super) fn set_tags(doc: &LoroDoc, id: SceneId, tags: &BTreeSet<String>) -> Result<()> {
    let scene = scene(doc, id)?;
    // A scene from before tags existed has none yet.
    let map = match child_map(&scene, TAGS) {
        Some(map) => map,
        None => scene
            .insert_container(TAGS, LoroMap::new())
            .internal_context("could not tag a scene")?,
    };
    for key in map.keys().map(|key| key.to_string()).collect::<Vec<_>>() {
        if !tags.contains(&key) {
            map.delete(&key).internal_context("could not tag a scene")?;
        }
    }
    for tag in tags {
        map.insert(tag, true)
            .internal_context("could not tag a scene")?;
    }
    Ok(())
}

/// Its source and origin, from the library's newer version.
pub(super) fn update_isf(doc: &LoroDoc, id: SceneId, isf: &IsfScene) -> Result<()> {
    write_isf(&scene(doc, id)?, isf)
}

fn write_isf(scene: &LoroMap, copy: &IsfScene) -> Result<()> {
    let (vertex_shader, imported, origin) = (
        to_loro(&copy.vertex_shader)?,
        to_loro(&copy.imported)?,
        to_loro(&copy.origin)?,
    );
    scene
        .insert(SOURCE, copy.source.as_str())
        .and_then(|()| scene.insert(VERTEX_SHADER, vertex_shader))
        .and_then(|()| scene.insert(IMPORTED, imported))
        .and_then(|()| scene.insert(ORIGIN, origin))
        .internal_context("could not write a library copy")
}

/// A scene showing the image file `scene.asset`.
pub(super) fn insert_image(doc: &LoroDoc, id: SceneId, scene: &ImageScene) -> Result<()> {
    write_image(&new_scene(doc, id, &scene.name, IMAGE)?, scene)
}

/// Its asset and origin, from the library's newer version.
pub(super) fn update_image(doc: &LoroDoc, id: SceneId, scene: &ImageScene) -> Result<()> {
    write_image(&self::scene(doc, id)?, scene)
}

fn write_image(map: &LoroMap, scene: &ImageScene) -> Result<()> {
    let origin = to_loro(&scene.origin)?;
    map.insert(ASSET, scene.asset.to_string())
        .and_then(|()| map.insert(ORIGIN, origin))
        .internal_context("could not write an image")
}

pub(super) fn insert_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = doc
        .get_map(ASSETS)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add an asset to the document")?;
    write_asset(&map, asset)
}

pub(super) fn update_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = child_map(&doc.get_map(ASSETS), &id.to_string())
        .with_internal_context(|| format!("asset {id} is not in the document"))?;
    write_asset(&map, asset)
}

pub(super) fn remove_asset(doc: &LoroDoc, id: AssetId) -> Result<()> {
    doc.get_map(ASSETS)
        .delete(&id.to_string())
        .internal_context("could not remove an asset from the document")
}

/// Each field under its own key, so two peers changing different ones both
/// keep theirs.
fn write_asset(map: &LoroMap, asset: &Asset) -> Result<()> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(asset).internal_context("could not serialize an asset")?
    else {
        return Err(internal_error!("an asset does not serialize as a map"));
    };
    for (key, value) in fields {
        map.insert(&key, to_loro(&value)?)
            .internal_context("could not write an asset")?;
    }
    Ok(())
}

/// Every asset the document holds.
pub(super) fn assets(doc: &LoroDoc) -> Result<BTreeMap<AssetId, Asset>> {
    let assets: BTreeMap<String, Asset> = from_loro(doc.get_map(ASSETS).get_deep_value())?;
    assets
        .into_iter()
        .map(|(id, asset)| Ok((id.parse()?, asset)))
        .collect()
}

pub(super) fn remove_scene(doc: &LoroDoc, id: SceneId) -> Result<()> {
    doc.get_map(SCENES)
        .delete(&id.to_string())
        .internal_context("could not remove a scene from the document")
}

pub(super) fn rename_scene(doc: &LoroDoc, id: SceneId, name: &str) -> Result<()> {
    scene(doc, id)?
        .insert(NAME, name)
        .internal_context("could not rename a scene")
}

pub(super) fn insert_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
    pos: Pos2,
) -> Result<()> {
    let node = scene_child(doc, scene, NODES)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    write_authored(&node, authored)?;
    write_pos(&node, pos)?;
    node.insert_container(PIN_VALUES, LoroMap::new())
        .internal_context("could not write a node's pin values")?;
    Ok(())
}

pub(super) fn remove_node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<()> {
    scene_child(doc, scene, NODES)?
        .delete(&id.to_string())
        .internal_context("could not remove a node from the document")
}

pub(super) fn set_pos(doc: &LoroDoc, scene: SceneId, id: NodeId, pos: Pos2) -> Result<()> {
    write_pos(&node(doc, scene, id)?, pos)
}

pub(super) fn set_authored(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
) -> Result<()> {
    write_authored(&node(doc, scene, id)?, authored)
}

pub(super) fn set_pin_value(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, scene, id)?, PIN_VALUES)
        .internal_context("a node in the document has no pin values")?;
    write_pin_value(&values, input, value)
}

pub(super) fn add_wire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    let source = WireSource {
        node: wire.from.node.to_string(),
        output: wire.from.output.0.to_string(),
    };
    scene_child(doc, scene, WIRES)?
        .insert(&wire_key(wire.to), to_loro(&source)?)
        .internal_context("could not add a wire to the document")
}

pub(super) fn remove_wire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    scene_child(doc, scene, WIRES)?
        .delete(&wire_key(wire.to))
        .internal_context("could not remove a wire from the document")
}

pub(super) fn scenes(doc: &LoroDoc) -> Result<StoredScenes> {
    let scenes: BTreeMap<String, SceneFields> = from_loro(doc.get_map(SCENES).get_deep_value())?;
    let mut stored = StoredScenes {
        graphs: BTreeMap::new(),
        isfs: BTreeMap::new(),
        images: BTreeMap::new(),
        tags: BTreeMap::new(),
        follow_origin: BTreeSet::new(),
    };
    for (id, fields) in scenes {
        let id: SceneId = id.parse()?;
        stored
            .tags
            .insert(id, fields.tags.keys().cloned().collect());
        if fields.follows_origin {
            stored.follow_origin.insert(id);
        }
        match fields.kind.as_str() {
            GRAPH => {
                let nodes = fields
                    .nodes
                    .into_iter()
                    .map(|(id, node)| Ok((id.parse()?, node)))
                    .collect::<Result<_>>()?;
                let wires = fields
                    .wires
                    .into_iter()
                    .map(|(key, source)| parse_wire(&key, source))
                    .collect::<Result<_>>()?;
                let scene = StoredScene {
                    name: fields.name,
                    order: fields.order,
                    nodes,
                    wires,
                };
                stored.graphs.insert(id, scene);
            }
            ISF => {
                let copy = IsfScene {
                    name: fields.name,
                    source: fields.source,
                    vertex_shader: fields.vertex_shader,
                    imported: fields.imported,
                    origin: fields
                        .origin
                        .with_internal_context(|| format!("library copy {id} has no origin"))?,
                };
                stored.isfs.insert(id, copy);
            }
            IMAGE => {
                let image = ImageScene {
                    name: fields.name,
                    asset: fields
                        .asset
                        .with_internal_context(|| format!("image {id} names no asset"))?,
                    origin: fields.origin,
                };
                stored.images.insert(id, image);
            }
            kind => return Err(internal_error!("scene {id} is of an unknown kind '{kind}'")),
        }
    }
    Ok(stored)
}

pub(super) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

fn parse_wire(key: &str, source: WireSource) -> Result<Wire<NodeId>> {
    let (to_node, input) = key
        .split_once('/')
        .internal_context("a wire in the document is not keyed by its input")?;
    Ok(Wire {
        from: OutPin {
            node: source.node.parse()?,
            output: OutputId(parse_id(&source.output)?),
        },
        to: InPin {
            node: to_node.parse()?,
            input: InputId(parse_id(input)?),
        },
    })
}

/// After an undo: puts back every field the undo changed although another
/// peer was the last to write it before - an undo reverts my own work, never
/// a teammate's newer one. Loro's undo alone writes my old value over it.
/// See `209-Undo Scope and Drag Preview.md`.
pub(super) fn keep_others_changes(doc: &LoroDoc, before: &Frontiers) -> Result<()> {
    let old = doc
        .fork_at(before)
        .internal_context("could not read the document as it was before the undo")?;
    let me = doc.peer_id();
    // A scene or a node the undo deleted loses a teammate's changes to it with
    // it: accepted, see 209.
    for (old_scene, scene) in common_children(&old.get_map(SCENES), &doc.get_map(SCENES)) {
        for field in [
            NAME,
            ORDER,
            SOURCE,
            VERTEX_SHADER,
            IMPORTED,
            ORIGIN,
            ASSET,
            FOLLOWS_ORIGIN,
        ] {
            keep_other_change(&old_scene, &scene, field, me)?;
        }
        if let (Some(old_nodes), Some(nodes)) =
            (child_map(&old_scene, NODES), child_map(&scene, NODES))
        {
            for (old_node, node) in common_children(&old_nodes, &nodes) {
                for field in [AUTHORED, POS] {
                    keep_other_change(&old_node, &node, field, me)?;
                }
                if let (Some(old_values), Some(values)) = (
                    child_map(&old_node, PIN_VALUES),
                    child_map(&node, PIN_VALUES),
                ) {
                    keep_other_changes_in(&old_values, &values, me)?;
                }
            }
        }
        for child in [WIRES, TAGS] {
            if let (Some(old_child), Some(child)) =
                (child_map(&old_scene, child), child_map(&scene, child))
            {
                keep_other_changes_in(&old_child, &child, me)?;
            }
        }
    }
    for (old_asset, asset) in common_children(&old.get_map(ASSETS), &doc.get_map(ASSETS)) {
        for field in [FILE, ORIGIN, CONTENT_HASH, REVISION] {
            keep_other_change(&old_asset, &asset, field, me)?;
        }
    }
    Ok(())
}

/// The child maps `old` and `map` both hold under one key, side by side.
fn common_children(old: &LoroMap, map: &LoroMap) -> Vec<(LoroMap, LoroMap)> {
    old.keys()
        .filter_map(|key| Some((child_map(old, &key)?, child_map(map, &key)?)))
        .collect()
}

fn keep_other_changes_in(old: &LoroMap, map: &LoroMap, me: PeerID) -> Result<()> {
    let keys: BTreeSet<String> = old
        .keys()
        .chain(map.keys())
        .map(|key| key.to_string())
        .collect();
    for key in keys {
        keep_other_change(old, map, &key, me)?;
    }
    Ok(())
}

fn keep_other_change(old: &LoroMap, map: &LoroMap, key: &str, me: PeerID) -> Result<()> {
    if old.get_last_editor(key).is_none_or(|editor| editor == me) {
        return Ok(());
    }
    let value_of = |entry: Option<ValueOrContainer>| match entry {
        Some(ValueOrContainer::Value(value)) => Some(value),
        _ => None,
    };
    let old_value = value_of(old.get(key));
    if old_value == value_of(map.get(key)) {
        return Ok(());
    }
    match old_value {
        Some(value) => map.insert(key, value),
        None => map.delete(key),
    }
    .internal_context("could not keep a teammate's change through an undo")
}

fn scene(doc: &LoroDoc, id: SceneId) -> Result<LoroMap> {
    child_map(&doc.get_map(SCENES), &id.to_string())
        .with_internal_context(|| format!("scene {id} is not in the document"))
}

fn scene_child(doc: &LoroDoc, id: SceneId, child: &str) -> Result<LoroMap> {
    child_map(&scene(doc, id)?, child)
        .with_internal_context(|| format!("scene {id} in the document has no {child}"))
}

fn node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, NODES)?, &id.to_string())
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

fn child_map(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(child)) => Some(child),
        _ => None,
    }
}

fn wire_key(to: InPin<NodeId>) -> String {
    format!("{}/{}", to.node, to.input.0)
}

fn parse_id(id: &str) -> Result<u64> {
    id.parse()
        .with_internal_context(|| format!("'{id}' in the document is not an id"))
}

fn write_authored(node: &LoroMap, authored: &AuthoredNode) -> Result<()> {
    node.insert(AUTHORED, to_loro(authored)?)
        .internal_context("could not write a node")
}

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// `None` puts the pin back to its default.
fn write_pin_value(values: &LoroMap, input: InputId, value: Option<&Value>) -> Result<()> {
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a pin value")
}

/// A typed value as a Loro value, through JSON: `LoroValue`'s human-readable
/// serde form is plain JSON.
fn to_loro<T: Serialize>(value: &T) -> Result<LoroValue> {
    let json =
        serde_json::to_value(value).internal_context("could not serialize for the document")?;
    serde_json::from_value(json).internal_context("could not convert for the document")
}

fn from_loro<T: DeserializeOwned>(value: LoroValue) -> Result<T> {
    let json = serde_json::to_value(value).internal_context("could not read the document")?;
    serde_json::from_value(json).internal_context("the document holds something unexpected")
}
