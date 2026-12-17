use super::bands::{read_bands, write_bands};
use super::switcher::{CLIPS, LAYERS};
use super::wires::wire_map;
use super::{
    BAKE_SETTING, BAND_ORDER, BANDS, BRIDGE, ENABLED, FILTER, HOP, KIND_VARIANT, NODE_KIND, NODES,
    OWNED, OWNED_ID, OWNED_OUTPUT, OWNER, POS, RENDERER, RESOLUTION_SCALE, SLOT_VALUES, SPLIT_PINS,
    StoredHeld, TABLES, TableFields, VALUES_SET_BY_OWNER, child_map, child_map_or_inserted,
    from_loro, insert_child, scene as scene_map, scene_child, to_loro,
};
use crate::document::{
    HeldAt, HolderId, NodeId, Owner, PinAddress, QualityTrade, SceneId, StoredKind, input_id,
};
use compiler::BakeSetting;
use compiler::particles::ParticleFilter;
use coollab_formats::InlineScene;
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutputId, Wire};
use loro::{Container, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use scene_format::Placed;
use serde::{Deserialize, Deserializer};
use slots::SlotPath;
use slots::prelude::Value;
use slots::{ResolutionScale, SlotId};
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredNode {
    #[serde(deserialize_with = "deserialize_stored_kind")]
    pub kind: StoredKind,
    /// None nested in its owner ([`StoredOwned`]), which gives it its own.
    #[serde(default)]
    pub pos: Pos2,
    #[serde(rename = "pin_values")]
    pub slot_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
    /// By `SlotPath`: read with [`Self::take_tables`].
    tables: BTreeMap<String, TableFields>,
    pub enabled: bool,
    pub filter: ParticleFilter<NodeId>,
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    /// Under the keys [`RESOLUTION_SCALE`] and [`BAKE_SETTING`], each written alone.
    #[serde(flatten)]
    pub quality: QualityTrade,
    /// The placements nested in its inputs, as their functions, by input ([`OWNED`]). A document
    /// of format 13 or older holds them as UiNodes of their own, each with its owner and a wire,
    /// nested here as read ([`nest_flat_owned`]).
    #[serde(default)]
    pub owned: BTreeMap<SlotId, StoredOwned>,
}

/// A UiNode its owner holds as the function of one of its inputs ([`OWNED`]).
pub(in crate::document) struct StoredOwned {
    pub id: NodeId,
    /// Its output feeding its owner's input, an `OutputId`'s number, as a wire stores it.
    pub output: String,
    pub node: StoredNode,
    /// Whether the document stores it as a document of format 13 or older did, a UiNode of its own
    /// beside its owner with a wire into its input, which [`nest_flat_owned`] nested as read.
    pub of_an_older_format: bool,
}

/// Its own keys taken out of the map, the rest read as a [`StoredNode`] - not with
/// `serde(flatten)`, through which a map keyed by numbers (its slot values) no longer reads.
impl<'de> Deserialize<'de> for StoredOwned {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let mut map = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
        let mut take = |key: &str| {
            map.remove(key)
                .ok_or_else(|| D::Error::custom(format!("a nested node holds no {key}")))
        };
        let id = serde_json::from_value(take(OWNED_ID)?).map_err(D::Error::custom)?;
        let output = serde_json::from_value(take(OWNED_OUTPUT)?).map_err(D::Error::custom)?;
        let of_an_older_format = map.remove(NESTED_AS_READ).is_some();
        let node =
            serde_json::from_value(serde_json::Value::Object(map)).map_err(D::Error::custom)?;
        Ok(Self {
            id,
            output,
            node,
            of_an_older_format,
        })
    }
}

/// The key [`nest_flat_owned`] marks a UiNode it nested with: never written to the document.
const NESTED_AS_READ: &str = "nested_as_read";

/// `nodes`, the UiNodes of a graph as the document stores them by id, each UiNode a document of
/// format 13 or older stores beside its owner - its owner `Owner::Input`, a wire of `wires` from it
/// into its owner's input - nested in its owner's map, as a newer document stores it ([`OWNED`]),
/// marked [`StoredOwned::of_an_older_format`]. One whose owner, or wire, is gone feeds nothing: it
/// is left out. The wire stays in `wires`, the document holding it.
pub(in crate::document) fn nest_flat_owned(
    nodes: &mut BTreeMap<NodeId, serde_json::Value>,
    wires: &BTreeSet<Wire<NodeId>>,
) {
    let mut flat: BTreeMap<NodeId, (NodeId, SlotId)> = (nodes.iter())
        .filter_map(|(id, raw)| Some((*id, fed_owner(raw)?)))
        .collect();
    // Each nested in its owner once those nested in it are: the deepest first. A cycle of owners,
    // which no build writes, is left as it is.
    while let Some(id) =
        (flat.keys().copied()).find(|id| !flat.values().any(|(owner, _)| owner == id))
    {
        let Some((owner, input)) = flat.remove(&id) else {
            break;
        };
        let Some(mut raw) = nodes.remove(&id) else {
            continue;
        };
        let to = InPin {
            node: owner,
            input: input_id(input.as_str()),
        };
        let Some(wire) = (wires.iter()).find(|wire| wire.from.node == id && wire.to == to) else {
            continue;
        };
        let Some(serde_json::Value::Object(holder)) = nodes.get_mut(&owner) else {
            continue;
        };
        let owned = holder
            .entry(OWNED)
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        let (serde_json::Value::Object(owned), serde_json::Value::Object(fields)) =
            (owned, &mut raw)
        else {
            continue;
        };
        // Nested again since, by a newer build: the newer nesting is kept.
        if owned.contains_key(input.as_str()) {
            continue;
        }
        fields.remove(OWNER);
        fields.insert(OWNED_ID.to_owned(), id.to_string().into());
        fields.insert(
            OWNED_OUTPUT.to_owned(),
            wire.from.output.0.to_string().into(),
        );
        fields.insert(NESTED_AS_READ.to_owned(), true.into());
        owned.insert(input.as_str().to_owned(), raw);
    }
}

/// `nodes`, the UiNodes of a graph as the document stores them by id, less each a document of
/// format 14 or older stores there for its graph to hold off its canvas - a particle scene's
/// renderer, its owner `Owner::Scene`, or a step of a wire's bridge, its owner `Owner::Wire`: they
/// are returned as a newer document stores them ([`RENDERER`], [`BRIDGE`]), marked
/// [`StoredHeld::of_an_older_format`], stored where they are.
pub(in crate::document) fn nest_flat_held(
    nodes: &mut BTreeMap<NodeId, serde_json::Value>,
) -> BTreeMap<NodeId, StoredHeld> {
    let flat: Vec<(NodeId, HeldAt)> = (nodes.iter())
        .filter_map(|(id, raw)| {
            let at = match owner_of(raw)? {
                Owner::Scene => HeldAt::Renderer,
                Owner::Wire { node, input, hop } => HeldAt::BridgeStep {
                    wire: InPin {
                        node,
                        input: input_id(input.as_str()),
                    },
                    hop,
                },
                Owner::Input { .. } => return None,
            };
            Some((*id, at))
        })
        .collect();
    (flat.into_iter())
        .filter_map(|(id, at)| {
            let raw = nodes.remove(&id)?;
            let held = StoredHeld {
                at,
                raw,
                of_an_older_format: true,
            };
            Some((id, held))
        })
        .collect()
}

/// The UiNode `raw`, a UiNode as [`node_read`] gives it, feeds as the function of its input, and
/// that input, for one a document of format 13 or older stores beside its owner; `None` for any
/// other.
pub(in crate::document) fn fed_owner(raw: &serde_json::Value) -> Option<(NodeId, SlotId)> {
    owner_of(raw)?
        .fed()
        .map(|(node, input)| (node, input.clone()))
}

/// What a document of format 14 or older stores as the owner of the UiNode `raw`, a UiNode as
/// [`node_read`] gives it: one it stores beside what holds it; `None` for any other.
pub(in crate::document) fn owner_of(raw: &serde_json::Value) -> Option<Owner> {
    serde_json::from_value::<Option<Owner>>(raw.get(OWNER)?.clone()).ok()?
}

impl StoredNode {
    pub fn split_pins(&self) -> Result<BTreeSet<PinAddress>> {
        self.split_pins
            .keys()
            .map(|key| PinAddress::from_key(key))
            .collect()
    }

    /// The tables it holds for its unwired Table inputs, by input, leaving it none.
    pub fn take_tables(&mut self) -> Result<BTreeMap<SlotPath, AuthoredTable>> {
        std::mem::take(&mut self.tables)
            .into_iter()
            .map(|(slot, table)| Ok((SlotPath::parse(&slot)?, table.read()?)))
            .collect()
    }
}

pub(in crate::document) fn insert_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    kind: &StoredKind,
    pos: Pos2,
) -> Result<()> {
    let node = insert_child(doc, scene, NODES, &id.to_string())?;
    write_fresh_node_fields(&node, kind)?;
    write_pos(&node, pos)?;
    write_values_set_by_owner(&node, &BTreeMap::new())
}

/// Adds the placement `id`, of `kind`, which the graph `scene` holds off its canvas `at`: under
/// [`RENDERER`] in its scene's map, or under [`BRIDGE`] in the map of the wire whose step it is,
/// which it goes with. Returns where it is stored.
pub(in crate::document) fn insert_held(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    at: HeldAt,
    kind: &StoredKind,
) -> Result<StoredAt> {
    let (holders, kind_of_holder) = match at {
        HeldAt::Renderer => (
            child_map_or_inserted(&scene_map(doc, scene)?, RENDERER)?,
            HolderKind::Renderer,
        ),
        HeldAt::BridgeStep { wire, .. } => (
            child_map_or_inserted(&wire_map(doc, scene, wire)?, BRIDGE)?,
            HolderKind::BridgeStep { wire },
        ),
    };
    let node = holders
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a held node to the document")?;
    write_fresh_node_fields(&node, kind)?;
    write_values_set_by_owner(&node, &BTreeMap::new())?;
    if let HeldAt::BridgeStep { hop, .. } = at {
        node.insert(HOP, i64::from(hop))
            .internal_context("could not write the step of a bridge")?;
    }
    Ok(StoredAt::root(kind_of_holder, id.into()))
}

/// Adds the placement `id`, of `kind`, as the function of the input `input` of `owner`, a
/// UiNode or a placement nested in turn, from its output `output`: nested in its owner's map,
/// which it goes with ([`OWNED`]).
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of a nested placement, each its own"
)]
pub(in crate::document) fn insert_owned(
    doc: &LoroDoc,
    scene: SceneId,
    owner: &StoredAt,
    input: &SlotId,
    id: NodeId,
    output: OutputId,
    kind: &StoredKind,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    let owned = child_map_or_inserted(&node(doc, scene, owner)?, OWNED)?;
    let node = owned
        .insert_container(input.as_str(), LoroMap::new())
        .internal_context("could not add an owned node to the document")?;
    node.insert(OWNED_ID, id.to_string())
        .internal_context("could not write an owned node's id")?;
    node.insert(OWNED_OUTPUT, output.0.to_string())
        .internal_context("could not write an owned node's output")?;
    write_fresh_node_fields(&node, kind)?;
    node.insert(VALUES_SET_BY_OWNER, to_loro(values_set_by_owner)?)
        .internal_context("could not write the values a node's owner declares")?;
    Ok(())
}

/// The fields of a UiNode of `kind` as it is placed, into its new map `node`: nothing set on it,
/// enabled, running on every particle, at the default quality.
pub(super) fn write_fresh_node_fields(node: &LoroMap, kind: &StoredKind) -> Result<()> {
    write_kind(node, kind)?;
    node.insert_container(SLOT_VALUES, LoroMap::new())
        .internal_context("could not write a node's slot values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    node.insert_container(TABLES, LoroMap::new())
        .internal_context("could not write a node's tables")?;
    write_enabled(node, true)?;
    write_filter(node, &ParticleFilter::default())?;
    let quality = QualityTrade::default();
    write_resolution_scale(node, quality.resolution_scale)?;
    write_bake(node, quality.bake_setting)
}

pub(in crate::document) fn set_resolution_scale(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    scale: ResolutionScale,
) -> Result<()> {
    write_resolution_scale(&node(doc, scene, at)?, scale)
}

pub(in crate::document) fn set_bake(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    bake: BakeSetting,
) -> Result<()> {
    write_bake(&node(doc, scene, at)?, bake)
}

pub(in crate::document) fn set_values_set_by_owner(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    write_values_set_by_owner(&node(doc, scene, at)?, values_set_by_owner)
}

pub(in crate::document) fn set_enabled(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    enabled: bool,
) -> Result<()> {
    write_enabled(&node(doc, scene, at)?, enabled)
}

pub(in crate::document) fn set_filter(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    filter: &ParticleFilter<NodeId>,
) -> Result<()> {
    write_filter(&node(doc, scene, at)?, filter)
}

/// Removes what is stored `at`, with what is nested in it: a UiNode on the canvas or nested in
/// its owner, a Switcher's clip or layer, a placement held off a graph's canvas, or a placement
/// nested in one.
pub(in crate::document) fn remove_node(doc: &LoroDoc, scene: SceneId, at: &StoredAt) -> Result<()> {
    let Some((input, holder)) = at.inputs.split_last() else {
        return holders_map(doc, scene, at.kind)?
            .delete(&at.root_key())
            .with_internal_context(|| format!("could not remove {} from the document", at.root));
    };
    let holder = StoredAt {
        inputs: holder.to_vec(),
        ..at.clone()
    };
    child_map(&node(doc, scene, &holder)?, OWNED)
        .with_internal_context(|| format!("{} holds nothing nested", holder.root))?
        .delete(input.as_str())
        .internal_context("could not remove an owned node from the document")
}

pub(in crate::document) fn set_pos(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    pos: Pos2,
) -> Result<()> {
    write_pos(&node(doc, scene, at)?, pos)
}

/// The output the placement at `at`, nested in an input, feeds it from ([`OWNED_OUTPUT`]).
pub(in crate::document) fn set_owned_output(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    output: OutputId,
) -> Result<()> {
    node(doc, scene, at)?
        .insert(OWNED_OUTPUT, output.0.to_string())
        .internal_context("could not write an owned node's output")
}

pub(in crate::document) fn set_kind(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    kind: &StoredKind,
) -> Result<()> {
    write_kind(&node(doc, scene, at)?, kind)
}

pub(in crate::document) fn set_slot_value(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, scene, at)?, SLOT_VALUES)
        .internal_context("a node in the document has no slot values")?;
    write_slot_value(&values, input, value)
}

/// Splits `pin`, or with `split` false, recomposes it.
pub(in crate::document) fn set_split(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    pin: &PinAddress,
    split: bool,
) -> Result<()> {
    let splits = child_map(&node(doc, scene, at)?, SPLIT_PINS)
        .internal_context("a node in the document has no split pins")?;
    let key = pin.key();
    if split {
        splits.insert(&key, true)
    } else {
        splits.delete(&key)
    }
    .internal_context("could not write whether a pin is split")
}

/// The UiNode `node` of the authored scene `scene`, as `scenes` reads it: `None`
/// once it is not there.
pub(in crate::document) fn node_read(
    doc: &LoroDoc,
    scene: SceneId,
    node: NodeId,
) -> Result<Option<serde_json::Value>> {
    holder_read(doc, scene, HolderKind::Node, &node.to_string())
}

/// The clip or the layer `holder` of the Switcher `scene` as the document stores it; `None` once
/// gone.
pub(in crate::document) fn switcher_holder_read(
    doc: &LoroDoc,
    scene: SceneId,
    holder: HolderId,
) -> Result<Option<serde_json::Value>> {
    match holder {
        HolderId::Node(clip) => holder_read(doc, scene, HolderKind::Clip, &clip.to_string()),
        HolderId::Layer(layer) => holder_read(doc, scene, HolderKind::Layer, &layer.to_string()),
    }
}

/// What holds inputs keyed `key` in the map of `kind` of the scene `scene`, as the document stores
/// it; `None` once gone.
fn holder_read(
    doc: &LoroDoc,
    scene: SceneId,
    kind: HolderKind,
    key: &str,
) -> Result<Option<serde_json::Value>> {
    match scene_child(doc, scene, kind.key())?.get(key) {
        Some(ValueOrContainer::Container(Container::Map(map))) => {
            Ok(Some(from_loro(map.get_deep_value())?))
        }
        Some(_) => Err(internal_error!("{key} in the document is not a map")),
        None => Ok(None),
    }
}

/// A UiNode as [`node_read`] gives it.
pub(in crate::document) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

/// The map stored `at`, holding a UiNode's fields: a canvas UiNode, a Switcher's clip or layer
/// (which holds its values and what is nested in it), a placement held off a graph's canvas, or a
/// placement nested in one ([`OWNED`]).
pub(super) fn node(doc: &LoroDoc, scene: SceneId, at: &StoredAt) -> Result<LoroMap> {
    let key = at.root_key();
    let mut map = child_map(&holders_map(doc, scene, at.kind)?, &key)
        .with_internal_context(|| format!("{} is not in scene {scene}", at.root))?;
    for input in &at.inputs {
        map = (child_map(&map, OWNED))
            .and_then(|owned| child_map(&owned, input.as_str()))
            .with_internal_context(|| format!("{} holds nothing nested in '{input}'", at.root))?;
    }
    Ok(map)
}

/// The maps holding what holds inputs, each keyed by id - a scene's, and a wire's bridge -: the
/// one table of them, which the writers ([`StoredAt`]) and the merge review (`field_at`) read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::document) enum HolderKind {
    /// A graph's UiNodes, and a document of format 14 or older's placements nested in an input or
    /// held off its canvas.
    Node,
    /// A Switcher's clips.
    Clip,
    /// A Switcher's layers.
    Layer,
    /// A particle scene's renderer, while it places none of its own: at most one.
    Renderer,
    /// The steps of the bridge of the wire into `wire`, in its map.
    BridgeStep { wire: InPin<NodeId> },
}

impl HolderKind {
    /// Those whose map is a scene's.
    const OF_A_SCENE: [HolderKind; 4] = [
        HolderKind::Node,
        HolderKind::Clip,
        HolderKind::Layer,
        HolderKind::Renderer,
    ];

    /// The key of its map in its scene's, or for a bridge's steps in its wire's.
    pub fn key(self) -> &'static str {
        match self {
            HolderKind::Node => NODES,
            HolderKind::Clip => CLIPS,
            HolderKind::Layer => LAYERS,
            HolderKind::Renderer => RENDERER,
            HolderKind::BridgeStep { .. } => BRIDGE,
        }
    }

    /// The kind whose map is keyed `key` in a scene's; `None` for any other key.
    pub fn of_key(key: &str) -> Option<Self> {
        Self::OF_A_SCENE.into_iter().find(|kind| kind.key() == key)
    }

    /// What holds inputs keyed `key` in its map.
    pub fn holder(self, key: &str) -> Result<HolderId> {
        Ok(match self {
            HolderKind::Node
            | HolderKind::Clip
            | HolderKind::Renderer
            | HolderKind::BridgeStep { .. } => HolderId::Node(key.parse()?),
            HolderKind::Layer => HolderId::Layer(key.parse()?),
        })
    }
}

/// The map of `kind` of the scene `scene`, its holders keyed by id.
fn holders_map(doc: &LoroDoc, scene: SceneId, kind: HolderKind) -> Result<LoroMap> {
    match kind {
        HolderKind::BridgeStep { wire } => child_map(&wire_map(doc, scene, wire)?, BRIDGE)
            .with_internal_context(|| {
                format!("the wire into {wire:?} in scene {scene} holds no bridge")
            }),
        HolderKind::Node | HolderKind::Clip | HolderKind::Layer | HolderKind::Renderer => {
            scene_child(doc, scene, kind.key())
        }
    }
}

/// Where the map of what holds inputs is in its scene: keyed by `root` in the map of `kind`, then
/// nested in the input of each placement down to it, outermost first ([`OWNED`]).
#[derive(Clone, Debug)]
pub(in crate::document) struct StoredAt {
    pub kind: HolderKind,
    pub root: HolderId,
    pub inputs: Vec<SlotId>,
}

impl StoredAt {
    /// `root`, in the map of `kind`.
    pub fn root(kind: HolderKind, root: HolderId) -> Self {
        Self {
            kind,
            root,
            inputs: Vec::new(),
        }
    }

    /// What is nested in the input `input` of what is stored here.
    pub fn nested_in(&self, input: &SlotId) -> Self {
        let mut inputs = self.inputs.clone();
        inputs.push(input.clone());
        Self {
            inputs,
            ..self.clone()
        }
    }

    /// What is nested, through `inputs` outermost first, in what is stored here.
    pub fn nested(mut self, inputs: Vec<SlotId>) -> Self {
        self.inputs.extend(inputs);
        self
    }

    fn root_key(&self) -> String {
        match self.root {
            HolderId::Node(node) => node.to_string(),
            HolderId::Layer(layer) => layer.to_string(),
        }
    }
}

/// `kind` as a map of its variant, under [`KIND_VARIANT`], and of each of its
/// fields, writing only the fields that changed: two peers editing two fields
/// of one UiNode both keep theirs. An Audio Levels' bands are written apart ([`write_bands`]).
fn write_kind(node: &LoroMap, kind: &StoredKind) -> Result<()> {
    let (variant, mut fields) = kind_fields(kind)?;
    let map = match child_map(node, NODE_KIND) {
        Some(map) => map,
        None => node
            .insert_container(NODE_KIND, LoroMap::new())
            .internal_context("could not write a node")?,
    };
    let bands = if let StoredKind::Placement(Placed::Inline(InlineScene::AudioLevels(bands))) = kind
    {
        fields.remove(BANDS);
        Some(bands.bands())
    } else {
        None
    };
    let mut written: Vec<(String, LoroValue)> = vec![(KIND_VARIANT.to_owned(), variant.into())];
    for (key, value) in fields {
        written.push((key, to_loro(&value)?));
    }
    for (key, value) in &written {
        let unchanged =
            matches!(map.get(key), Some(ValueOrContainer::Value(held)) if held == *value);
        if !unchanged {
            map.insert(key, value.clone())
                .internal_context("could not write a node")?;
        }
    }
    let gone: Vec<String> = map
        .keys()
        .map(|key| key.to_string())
        .filter(|key| !written.iter().any(|(written, _)| written == key))
        .filter(|key| bands.is_none() || (key != BANDS && key != BAND_ORDER))
        .collect();
    for key in gone {
        map.delete(&key)
            .internal_context("could not write a node")?;
    }
    match bands {
        Some(bands) => write_bands(&map, bands),
        None => Ok(()),
    }
}

/// The name of `kind`'s variant, and its fields.
fn kind_fields(kind: &StoredKind) -> Result<(String, serde_json::Map<String, serde_json::Value>)> {
    let serde_json::Value::Object(variant) =
        serde_json::to_value(kind).internal_context("could not serialize a node's kind")?
    else {
        return Err(internal_error!("a node's kind does not serialize as a map"));
    };
    let mut variant = variant.into_iter();
    let (Some((name, serde_json::Value::Object(fields))), None) = (variant.next(), variant.next())
    else {
        return Err(internal_error!(
            "a node's kind does not serialize as one variant of fields"
        ));
    };
    Ok((name, fields))
}

/// What [`write_kind`] wrote, as `StoredKind` deserializes: `{"Scene": {..}}`.
fn kind_from_stored(stored: serde_json::Value) -> serde_json::Result<StoredKind> {
    let serde_json::Value::Object(mut fields) = stored else {
        return Err(serde::de::Error::custom("a node's kind is no map"));
    };
    let Some(serde_json::Value::String(variant)) = fields.remove(KIND_VARIANT) else {
        return Err(serde::de::Error::custom(
            "a node's kind names its variant by no text",
        ));
    };
    if let Some(order) = fields.remove(BAND_ORDER) {
        let maps = fields.remove(BANDS).unwrap_or_default();
        let bands = read_bands(maps, order).map_err(serde::de::Error::custom)?;
        fields.insert(BANDS.to_owned(), serde_json::to_value(bands)?);
    }
    serde_json::from_value(serde_json::Value::Object(
        [(variant, serde_json::Value::Object(fields))]
            .into_iter()
            .collect(),
    ))
}

fn deserialize_stored_kind<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<StoredKind, D::Error> {
    let stored = serde_json::Value::deserialize(deserializer)?;
    kind_from_stored(stored).map_err(serde::de::Error::custom)
}

/// The kind `stored` holds - [`write_kind`]'s map, as Loro reads it - its
/// field `key` set to `value`: what one side of a conflict on that field
/// makes of it.
pub(in crate::document) fn kind_with_field(
    stored: LoroValue,
    key: &str,
    value: LoroValue,
) -> Result<StoredKind> {
    let mut fields: serde_json::Map<String, serde_json::Value> = from_loro(stored)?;
    match value {
        LoroValue::Null => fields.remove(key),
        value => fields.insert(key.to_owned(), from_loro(value)?),
    };
    kind_from_stored(serde_json::Value::Object(fields))
        .internal_context("a node's kind in the document is malformed")
}

fn write_enabled(node: &LoroMap, enabled: bool) -> Result<()> {
    node.insert(ENABLED, enabled)
        .internal_context("could not write whether a node is enabled")
}

fn write_resolution_scale(node: &LoroMap, scale: ResolutionScale) -> Result<()> {
    node.insert(RESOLUTION_SCALE, scale.get())
        .internal_context("could not write a node's resolution scale")
}

fn write_bake(node: &LoroMap, bake: BakeSetting) -> Result<()> {
    node.insert(BAKE_SETTING, to_loro(&bake)?)
        .internal_context("could not write a node's bake switch")
}

/// Written whole: set when the placement is placed for its holder, or taken from it.
pub(super) fn write_values_set_by_owner(
    node: &LoroMap,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    node.insert(VALUES_SET_BY_OWNER, to_loro(values_set_by_owner)?)
        .internal_context("could not write the values a node's owner declares")
}

/// Written whole: an edit of it carries the whole filter.
fn write_filter(node: &LoroMap, filter: &ParticleFilter<NodeId>) -> Result<()> {
    node.insert(FILTER, to_loro(filter)?)
        .internal_context("could not write a node's filter")
}

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// `None` puts the input back to its default.
fn write_slot_value(values: &LoroMap, input: InputId, value: Option<&Value>) -> Result<()> {
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a slot value")
}
