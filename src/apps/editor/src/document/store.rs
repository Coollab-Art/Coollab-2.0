//! How the document is laid out in its `LoroDoc`: a map of scenes keyed by
//! id, each holding its name, its place among the others, and - created with
//! the scene, so two peers' first UiNodes in it can't overwrite each other - a
//! map of UiNodes keyed by id and a map of wires keyed by the input they plug
//! into, which holds one. A UiNode is a map of what was authored, its position
//! and, created with it, a map of its pin values and one of its split pins,
//! keyed by `PinAddress::key`. A scene read from a file
//! holds its source, with its files located at assets, as one value, which
//! an update replaces whole. Each scene is contained: it is
//! exported, deleted and undone as one subtree. Next to the scenes, a map of
//! the assets - the files they use - keyed by id, one of the sessions that
//! wrote to the document - who each is - keyed by session, one of who misses
//! which linked file, keyed by `<asset>/<machine>` so each machine writes
//! keys of its own. See
//! `207-Project Document and Sync.md`, `208-Project Assets.md` and
//! `211-Scenes and Library Copies.md`.

use super::{
    Asset, AssetId, AuthoredNode, Field, NodeId, Origin, Person, PinAddress, SceneId,
    SceneInProject, SceneSource,
};
use coollab_scenes::FileSource;
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{Container, Frontiers, Index, LoroDoc, LoroMap, LoroValue, PeerID, ValueOrContainer};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

const SCENES: &str = "scenes";
const NAME: &str = "name";
const ORDER: &str = "order";
const KIND: &str = "kind";
const GRAPH: &str = "graph";
/// The kind of a scene read from a file.
const FILE_SCENE: &str = "file";
const SOURCE: &str = "source";
const ORIGIN: &str = "origin";
const NODES: &str = "nodes";
const WIRES: &str = "wires";
const AUTHORED: &str = "authored";
const POS: &str = "pos";
const PIN_VALUES: &str = "pin_values";
const SPLIT_PINS: &str = "split_pins";
const ASSETS: &str = "assets";
const SESSIONS: &str = "sessions";
const MISSING: &str = "missing";
const FILE: &str = "file";
const COPY_FROM: &str = "copy_from";
const REVISION: &str = "revision";
const CONTENT_HASH: &str = "content_hash";
const TAGS: &str = "tags";
const FOLLOWS_ORIGIN: &str = "follows_origin";

/// A scene as the document holds it, a graph's UiNodes unparsed: comparing one
/// with what was projected last tells whether it changed, without parsing
/// it.
pub(super) type StoredScene = SceneInProject<StoredGraph>;

pub(super) struct StoredGraph {
    /// Where it sits among the graphs: they are listed by increasing order.
    pub order: f64,
    pub nodes: BTreeMap<NodeId, serde_json::Value>,
    /// Those whose UiNodes are gone included, for the caller to leave out.
    pub wires: BTreeSet<Wire<NodeId>>,
}

/// A scene's fields, as the Loro map holds them.
#[derive(Deserialize)]
struct SceneFields {
    name: String,
    #[serde(default)]
    tags: BTreeMap<String, bool>,
    #[serde(default)]
    follows_origin: bool,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(flatten)]
    source: SourceFields,
}

/// The fields of each kind, told apart by `kind`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SourceFields {
    Graph {
        #[serde(default)]
        order: f64,
        #[serde(default)]
        nodes: BTreeMap<String, serde_json::Value>,
        #[serde(default)]
        wires: BTreeMap<String, WireSource>,
    },
    File {
        source: FileSource<AssetId>,
    },
    /// A kind this version does not read: opening the project fails, naming
    /// the scene.
    #[serde(other)]
    Unread,
}

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(super) struct StoredNode {
    pub authored: AuthoredNode,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
}

impl StoredNode {
    pub fn split_pins(&self) -> Result<BTreeSet<PinAddress>> {
        self.split_pins
            .keys()
            .map(|key| PinAddress::from_key(key))
            .collect()
    }
}

/// Where a wire comes from. Ids are written as decimal strings: an id is a
/// 64-bit hash, which a Loro integer (signed) can't hold.
#[derive(Serialize, Deserialize)]
struct WireSource {
    node: String,
    output: String,
}

pub(super) fn insert_scene(doc: &LoroDoc, id: SceneId, name: &str, order: f64) -> Result<()> {
    let scene = new_scene(doc, id, name)?;
    scene
        .insert(KIND, GRAPH)
        .and_then(|()| scene.insert(ORDER, order))
        .internal_context("could not write a scene")?;
    for child in [NODES, WIRES] {
        scene
            .insert_container(child, LoroMap::new())
            .internal_context("could not write a scene")?;
    }
    Ok(())
}

/// A scene read from a file: its UiNodes name it.
pub(super) fn insert_file_scene(
    doc: &LoroDoc,
    id: SceneId,
    name: &str,
    origin: Option<&Origin>,
    source: &FileSource<AssetId>,
) -> Result<()> {
    let scene = new_scene(doc, id, name)?;
    scene
        .insert(KIND, FILE_SCENE)
        .internal_context("could not write a scene")?;
    write_file_scene(&scene, origin, source)
}

/// A scene, its tags made with it, so two peers' first tags on it can't
/// overwrite each other.
fn new_scene(doc: &LoroDoc, id: SceneId, name: &str) -> Result<LoroMap> {
    let scene = doc
        .get_map(SCENES)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a scene to the document")?;
    scene
        .insert(NAME, name)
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

/// What the scene at `id` holds and where it came from, replaced: the newer
/// version of its origin.
pub(super) fn update_file_scene(
    doc: &LoroDoc,
    id: SceneId,
    origin: Option<&Origin>,
    source: &FileSource<AssetId>,
) -> Result<()> {
    write_file_scene(&scene(doc, id)?, origin, source)
}

fn write_file_scene(
    scene: &LoroMap,
    origin: Option<&Origin>,
    source: &FileSource<AssetId>,
) -> Result<()> {
    scene
        .insert(ORIGIN, to_loro(&origin)?)
        .internal_context("could not write a scene")?;
    scene
        .insert(SOURCE, to_loro(source)?)
        .internal_context("could not write a scene")
}

pub(super) fn insert_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = doc
        .get_map(ASSETS)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add an asset to the document")?;
    write_fields(&map, asset)
}

pub(super) fn update_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = child_map(&doc.get_map(ASSETS), &id.to_string())
        .with_internal_context(|| format!("asset {id} is not in the document"))?;
    write_fields(&map, asset)
}

pub(super) fn remove_asset(doc: &LoroDoc, id: AssetId) -> Result<()> {
    doc.get_map(ASSETS)
        .delete(&id.to_string())
        .internal_context("could not remove an asset from the document")
}

/// Each field of `value` under its own key, so two peers changing different
/// ones both keep theirs.
fn write_fields<T: Serialize>(map: &LoroMap, value: &T) -> Result<()> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(value).internal_context("could not serialize for the document")?
    else {
        return Err(internal_error!(
            "a record of the document does not serialize as a map"
        ));
    };
    for (key, value) in fields {
        map.insert(&key, to_loro(&value)?)
            .internal_context("could not write to the document")?;
    }
    Ok(())
}

/// Who the session `session` is. Written once per session, by it alone.
pub(super) fn insert_session(doc: &LoroDoc, session: &str, person: &Person) -> Result<()> {
    doc.get_map(SESSIONS)
        .insert(session, to_loro(person)?)
        .internal_context("could not record who the session is")
}

/// Who each session that wrote to the document is.
pub(super) fn sessions(doc: &LoroDoc) -> Result<BTreeMap<String, Person>> {
    from_loro(doc.get_map(SESSIONS).get_deep_value())
}

/// Writes that the person on the machine `machine_id` misses the file of
/// `asset`, or with `None`, that they found it again.
pub(super) fn set_missing(
    doc: &LoroDoc,
    asset: AssetId,
    machine_id: &str,
    person: Option<&str>,
) -> Result<()> {
    let map = doc.get_map(MISSING);
    let key = format!("{asset}/{machine_id}");
    match person {
        Some(person) => map.insert(&key, person),
        None => map.delete(&key),
    }
    .internal_context("could not write who misses a file")
}

/// Who misses which linked file: the persons, by machine, by asset.
pub(super) fn missing(doc: &LoroDoc) -> Result<BTreeMap<AssetId, BTreeMap<String, String>>> {
    let flat: BTreeMap<String, String> = from_loro(doc.get_map(MISSING).get_deep_value())?;
    let mut missing: BTreeMap<AssetId, BTreeMap<String, String>> = BTreeMap::new();
    for (key, person) in flat {
        let (asset, machine_id) = key
            .split_once('/')
            .internal_context("a missing file in the document is not keyed by asset and machine")?;
        missing
            .entry(asset.parse()?)
            .or_default()
            .insert(machine_id.to_owned(), person);
    }
    Ok(missing)
}

/// What the field at `path`, from the document's root, is - as far as the
/// merge review tells fields apart.
pub(super) fn field_at(path: &[Index]) -> Field {
    let keys: Vec<String> = path
        .iter()
        .map(|index| match index {
            Index::Key(key) => key.to_string(),
            Index::Seq(position) => position.to_string(),
            Index::Node(node) => format!("{node:?}"),
        })
        .collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let parsed = match keys.as_slice() {
        [SCENES, scene, NAME] => scene.parse().ok().map(Field::SceneName),
        [SCENES, _, NODES, node, POS] => node.parse().ok().map(Field::NodePosition),
        [SCENES, _, NODES, node, AUTHORED] => node.parse().ok().map(Field::Node),
        [SCENES, _, NODES, node, PIN_VALUES, input] => node
            .parse()
            .ok()
            .zip(input.parse().ok())
            .map(|(node, input)| Field::PinValue(node, InputId(input))),
        [SCENES, _, NODES, node, SPLIT_PINS, key] => node
            .parse()
            .ok()
            .zip(PinAddress::from_key(key).ok())
            .map(|(node, pin)| Field::SplitPin(node, pin)),
        _ => None,
    };
    parsed.unwrap_or_else(|| Field::Other(keys.join("/")))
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
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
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

/// Splits `pin`, or with `split` false, recomposes it.
pub(super) fn set_split(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    pin: &PinAddress,
    split: bool,
) -> Result<()> {
    let splits = child_map(&node(doc, scene, id)?, SPLIT_PINS)
        .internal_context("a node in the document has no split pins")?;
    let key = pin.key();
    match split {
        true => splits.insert(&key, true),
        false => splits.delete(&key),
    }
    .internal_context("could not write whether a pin is split")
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

/// Every scene the document holds; an error for one of a kind this version
/// does not read.
pub(super) fn scenes(doc: &LoroDoc) -> Result<BTreeMap<SceneId, StoredScene>> {
    let scenes: BTreeMap<String, SceneFields> = from_loro(doc.get_map(SCENES).get_deep_value())?;
    let mut stored = BTreeMap::new();
    for (id, fields) in scenes {
        let source = match fields.source {
            SourceFields::Graph {
                order,
                nodes,
                wires,
            } => SceneSource::Graph(StoredGraph {
                order,
                nodes: nodes
                    .into_iter()
                    .map(|(id, node)| Ok((id.parse()?, node)))
                    .collect::<Result<_>>()?,
                wires: wires
                    .into_iter()
                    .map(|(key, source)| parse_wire(&key, source))
                    .collect::<Result<_>>()?,
            }),
            SourceFields::File { source } => SceneSource::File(source),
            SourceFields::Unread => {
                return Err(user_error!(
                    "the scene '{}' was saved by another version of Coollab, and this one cannot read it",
                    fields.name
                )
                .fix("open the project with the version of Coollab that saved it, remove the scene there, and add it again here"));
            }
        };
        let scene = SceneInProject {
            name: fields.name,
            tags: fields.tags.into_keys().collect(),
            follows_origin: fields.follows_origin,
            origin: fields.origin,
            source,
        };
        stored.insert(id.parse()?, scene);
    }
    Ok(stored)
}

/// The UiNode `node` of the graph scene `scene`, as `scenes` reads it: `None`
/// once it is not there.
pub(super) fn node_read(
    doc: &LoroDoc,
    scene: SceneId,
    node: NodeId,
) -> Result<Option<serde_json::Value>> {
    match scene_child(doc, scene, NODES)?.get(&node.to_string()) {
        Some(ValueOrContainer::Container(Container::Map(map))) => {
            Ok(Some(from_loro(map.get_deep_value())?))
        }
        Some(_) => Err(internal_error!("node {node} in the document is not a map")),
        None => Ok(None),
    }
}

/// The wire into `to` of the graph scene `scene`, `None` once it is not
/// there.
pub(super) fn wire_read(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
) -> Result<Option<Wire<NodeId>>> {
    let key = wire_key(to);
    match scene_child(doc, scene, WIRES)?.get(&key) {
        Some(ValueOrContainer::Value(value)) => Ok(Some(parse_wire(&key, from_loro(value)?)?)),
        Some(_) => Err(internal_error!("wire {key} in the document is not a value")),
        None => Ok(None),
    }
}

/// The input a wire key names: what replaces or removes the wire into it.
pub(super) fn wire_key_input(key: &str) -> Result<InPin<NodeId>> {
    let (to_node, input) = key
        .split_once('/')
        .internal_context("a wire in the document is not keyed by its input")?;
    Ok(InPin {
        node: to_node.parse()?,
        input: InputId(parse_id(input)?),
    })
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
    // A scene or a UiNode the undo deleted loses a teammate's changes to it
    // with it: accepted, see `209-Undo Scope and Drag Preview.md`.
    for (old_scene, scene) in common_children(&old.get_map(SCENES), &doc.get_map(SCENES)) {
        for field in [NAME, ORDER, SOURCE, ORIGIN, FOLLOWS_ORIGIN] {
            keep_other_change(&old_scene, &scene, field, me)?;
        }
        if let (Some(old_nodes), Some(nodes)) =
            (child_map(&old_scene, NODES), child_map(&scene, NODES))
        {
            for (old_node, node) in common_children(&old_nodes, &nodes) {
                for field in [AUTHORED, POS] {
                    keep_other_change(&old_node, &node, field, me)?;
                }
                for child in [PIN_VALUES, SPLIT_PINS] {
                    if let (Some(old_child), Some(child)) =
                        (child_map(&old_node, child), child_map(&node, child))
                    {
                        keep_other_changes_in(&old_child, &child, me)?;
                    }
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
        for field in [FILE, COPY_FROM, CONTENT_HASH, REVISION] {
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

pub(super) fn from_loro<T: DeserializeOwned>(value: LoroValue) -> Result<T> {
    let json = serde_json::to_value(value).internal_context("could not read the document")?;
    serde_json::from_value(json).internal_context("the document holds something unexpected")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Never left out: the files it reads would then look unused, and a
    /// cleanup would remove them.
    #[test]
    fn a_scene_of_a_kind_this_version_does_not_read_is_an_error() {
        let doc = LoroDoc::new();
        let old = doc
            .get_map(SCENES)
            .insert_container(&SceneId::from_raw(1).to_string(), LoroMap::new())
            .unwrap();
        old.insert(NAME, "old.fs").unwrap();
        old.insert(KIND, "isf").unwrap();
        old.insert("fragment", "void main() {}").unwrap();
        insert_scene(&doc, SceneId::from_raw(2), "Scene 1", 0.0).unwrap();

        assert!(scenes(&doc).is_err());
    }
}
