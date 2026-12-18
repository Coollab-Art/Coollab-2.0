//! How the document is laid out in its `LoroDoc`: a map of scenes keyed by
//! id, each holding its name, its place among the others, and - created with
//! the scene, so two peers' first UiNodes in it can't overwrite each other - a
//! map of UiNodes keyed by id and a map of wires keyed by the input they plug
//! into, which holds one. A wire is a map of its source - a UiNode and its
//! output, each its own key - and, created with it, a map of the conversion
//! chosen on it, a key per part, so a peer changing its source and another
//! its conversion both keep theirs. A UiNode is a map
//! of what it is, its position and, created with it, a map of its slot
//! values and one of its split pins, keyed by `PinAddress::key`. What it is
//! (`StoredKind`) is a map of its variant's name, under `kind`, and of each
//! of the variant's fields, which an edit writes only when they change, so
//! two peers editing two fields of one UiNode both keep theirs. What a graph holds off its
//! canvas is held as a UiNode is, by what holds it: a particle scene's renderer in a map of the
//! scene's, a step of a wire's bridge in a map of the wire's. An Audio
//! Levels UiNode's bands are held as a table's rows are, below. A format
//! scene holds its source, with its files located at assets, as one value,
//! which an update replaces whole. An authored table holds a map of its
//! columns keyed by id - each a map of its name, ValueType, alpha, role and rank -
//! with a movable list of their ids for their order, and a map of its rows
//! keyed by id - each a map of its cells keyed by column id, as text - with
//! a movable list for their order: a cell edit sets one key, so two people
//! editing one table merge, and a removed column leaves its cells behind,
//! ignored, for an undo to find. Each scene is contained: it is exported,
//! deleted and undone as one subtree. Next to the scenes, a map of
//! the assets - the files they use - keyed by id, one of the sessions that
//! wrote to the document - who each is - keyed by session, one of who misses
//! which linked file, keyed by `<asset>/<machine>` so each machine writes
//! keys of its own, one of the controller mappings, keyed by id, each a
//! map of its fields, written only when they change, one of how each
//! control's messages are read, keyed by the control, one of how the
//! project plays, its speed, and one of where its audio comes from. See
//! `207-Project Document and Sync.md`, `208-Project Assets.md`,
//! `211-Scenes and Library Copies.md` and
//! `257-Authored Tables in the Document.md`.

mod assets;
mod audio;
mod bands;
mod control_readings;
mod controller_mappings;
mod nodes;
mod playback;
mod switcher;
mod tables;
mod undo;
mod wires;

pub(super) use assets::{assets, insert_asset, missing, remove_asset, set_missing, update_asset};
pub(super) use audio::{AUDIO, audio_source, set_audio_source};
pub(super) use control_readings::{CONTROL_READINGS, control_readings, set_control_reading};
pub(super) use controller_mappings::{
    CONTROLLER_MAPPINGS, controller_mappings, insert_controller_mapping, remove_controller_mapping,
    set_controller_mapping,
};
pub(super) use nodes::{
    HolderKind, StoredAt, StoredNode, StoredOwned, insert_held, insert_node, insert_owned,
    kind_with_field, node_read, owner_of, parse_node, remove_node, set_bake, set_enabled,
    set_filter, set_kind, set_pos, set_resolution_scale, set_slot_value, set_split,
    set_values_set_by_owner, switcher_holder_read,
};
pub(super) use playback::{PLAYBACK, playback_speed, set_playback_speed};
pub(super) use switcher::{
    CLIPS, GRID_COLUMNS, LAYERS, StoredClipFields, StoredLayer, StoredSwitcher, insert_clip,
    insert_grid_column, insert_layer, remove_grid_column, set_clip_cell, set_clip_while_hidden,
    set_default_while_hidden, set_grid_column_name, set_grid_column_order, set_layer_name,
    set_layer_order, switcher_read,
};
pub(super) use tables::{
    add_column, convert_to_authored_table, insert_node_table, insert_row, insert_table_scene,
    read_table, remove_column, remove_row, set_cell, set_column, table_map,
};
pub(super) use undo::keep_others_changes;
pub(super) use wires::{
    add_wire, remove_wire, rewire, set_wire_conversion, wire_key_input, wire_read,
};

use super::{
    AssetId, AuthoredSceneSpec, Dependencies, EntryInProject, EntrySource, Field, HeldBy, HolderId,
    NodeId, Origin, Person, PinAddress, PortableScene, SceneId,
};
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ParticleSceneSettings;
use coollab_scenes::CopySource;
use egui_noodle::{InPin, InputId, Wire};
use loro::{
    Container, Index, LoroDoc, LoroMap, LoroMovableList, LoroText, LoroValue, ValueOrContainer,
};
use scene_format::EntryMetadata;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use slots::{Conversion, ResolutionScale};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use tables::TableFields;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};
use wires::{WireFields, parse_wire};

pub(in crate::document) const SCENES: &str = "scenes";
const NAME: &str = "name";
const ORDER: &str = "order";
const KIND: &str = "kind";
const GRAPH: &str = "graph";
/// The kind of a particle scene.
const PARTICLES: &str = "particles";
const DIMENSION: &str = "dimension";
const SHAPE: &str = "shape";
/// The kind of a copy, stored as `file`, which documents already
/// hold.
const FILE_SCENE: &str = "file";
const SOURCE: &str = "source";
const ORIGIN: &str = "origin";
pub(in crate::document) const NODES: &str = "nodes";
pub(in crate::document) const WIRES: &str = "wires";
/// What a UiNode is (`StoredKind`): `StoredNode`'s field of that name, which
/// serde reads by it.
const NODE_KIND: &str = "kind";
/// The key of the name of a `NODE_KIND` map's variant (`Scene`, `Input`).
const KIND_VARIANT: &str = "kind";
/// An Audio Levels UiNode's bands, in its `NODE_KIND` map, keyed by id: `AudioBands`'s field of
/// that name, which serde reads by it.
const BANDS: &str = "bands";
/// The order of [`BANDS`]: a movable list of their ids.
const BAND_ORDER: &str = "band_order";
const POS: &str = "pos";
/// Named before slots were told from the pins drawing them: a project keeps it.
const SLOT_VALUES: &str = "pin_values";
const SPLIT_PINS: &str = "split_pins";
/// The tables a UiNode holds for its unwired Table inputs, by input.
const TABLES: &str = "tables";
const ENABLED: &str = "enabled";
const FILTER: &str = "filter";
const RESOLUTION_SCALE: &str = "resolution_scale";
const BAKE_SETTING: &str = "bake_setting";
/// What holds a placement a document of format 14 or older stores beside it, a UiNode of its own
/// (`Owner`): never written since.
const OWNER: &str = "owner";
/// A particle scene's renderer while it places none of its own, in a map of its scene's keyed by
/// its id, holding a UiNode's keys but its position, plus [`OWNED`].
pub(in crate::document) const RENDERER: &str = "renderer";
/// The steps of a wire's bridge, in a map of its wire's keyed by their ids, each holding a
/// UiNode's keys but its position, plus [`OWNED`] and [`HOP`]: gone with the wire.
pub(in crate::document) const BRIDGE: &str = "bridge";
/// Which step of its wire's bridge a placement is, from the wire's source.
const HOP: &str = "hop";
/// The values its holder's default sets on the inputs of a nested placement.
const VALUES_SET_BY_OWNER: &str = "values_set_by_owner";
/// The placements nested in the inputs of a UiNode or of a placement nested in turn, as the
/// functions of those inputs, by input: each a map of a UiNode's keys, but its position and
/// owner, which its holder gives, plus [`OWNED_ID`] and, where it has one, [`OWNED_OUTPUT`].
/// Nested in its holder, it goes with it, and needs no wire.
const OWNED: &str = "owned";
/// A nested placement's id, in its map under [`OWNED`].
const OWNED_ID: &str = "id";
/// The output a nested placement was wired from into its holder's input, an `OutputId`'s number
/// as a wire stores it, in its map under [`OWNED`]: written only for one nested from a wire
/// (collapsed, pasted), read only where its scene has several outputs fitting the input
/// (`coollab_formats::output_feeding`). A document of format 15 or older writes it on every
/// nested placement, from whatever scene was first placed there: read the same way, such a stale
/// output, which its scene no longer has or which another fitting the input outranks, is never
/// read.
const OWNED_OUTPUT: &str = "output";
pub(in crate::document) const ASSETS: &str = "assets";
pub(in crate::document) const SESSIONS: &str = "sessions";
pub(in crate::document) const MISSING: &str = "missing";
const FILE: &str = "file";
const COPY_FROM: &str = "copy_from";
const REVISION: &str = "revision";
const CONTENT_HASH: &str = "content_hash";
const FOLDER: &str = "folder";
/// A map of a scene's metadata, each part edited apart so peers' edits
/// merge: its categories and its keywords, sets (`value -> true`), and its
/// description, a text.
const METADATA: &str = "metadata";
const CATEGORIES: &str = "categories";
const KEYWORDS: &str = "keywords";
const DESCRIPTION: &str = "description";
/// A copy's `Dependencies`, or an authored scene's.
const DEPENDENCIES: &str = "dependencies";
/// The kind of an authored table.
const TABLE_SCENE: &str = "table";
const COLUMNS: &str = "columns";
const COLUMN_ORDER: &str = "column_order";
const ROWS: &str = "rows";
const ROW_ORDER: &str = "row_order";
const ROLE: &str = "role";
const ALPHA: &str = "alpha";
/// A column's ValueType: `ColumnFields`'s field of that name, which serde
/// reads by it.
const VALUE_TYPE: &str = "value_type";
/// Where a wire comes from: a UiNode, and its output.
const WIRE_NODE: &str = "node";
const WIRE_OUTPUT: &str = "output";
const CONVERSION: &str = "conversion";

/// A scene as the document holds it, a graph's UiNodes and a Switcher's placements unparsed:
/// comparing one with what was projected last tells whether it changed, without parsing it.
pub(super) type StoredScene = EntryInProject<StoredGraph, StoredSwitcher>;

pub(super) struct StoredGraph {
    /// Where it sits among the graphs: they are listed by increasing order.
    pub order: f64,
    /// The user's trade of the whole scene's image for speed (`UiGraph::resolution_scale`).
    pub resolution_scale: ResolutionScale,
    pub nodes: BTreeMap<NodeId, serde_json::Value>,
    /// Those whose UiNodes are gone included, for the caller to leave out.
    pub wires: BTreeSet<Wire<NodeId>>,
    /// The conversion chosen on each wire that has one, by its input.
    pub conversions: BTreeMap<InPin<NodeId>, Conversion>,
    /// What it holds off its canvas, by id.
    pub held: BTreeMap<NodeId, StoredHeld>,
}

/// A placement a graph holds off its canvas, as the document stores it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StoredHeld {
    pub held_by: HeldBy<InPin<NodeId>>,
    /// Its map, a UiNode's.
    pub raw: serde_json::Value,
    /// Whether the document stores it as a document of format 14 or older did: a UiNode of its
    /// own, on the canvas, with its owner ([`nodes::take_flat_held`]).
    pub of_an_older_format: bool,
}

impl StoredHeld {
    /// `raw`, held by `held_by` as a document of format 15 or newer stores it.
    fn new(held_by: HeldBy<InPin<NodeId>>, raw: serde_json::Value) -> Self {
        Self {
            held_by,
            raw,
            of_an_older_format: false,
        }
    }

    /// `raw`, held by `held_by`, as a document of format 14 or older stores it: a UiNode of its
    /// own, on the canvas, with its owner.
    pub fn of_an_older_format(held_by: HeldBy<InPin<NodeId>>, raw: serde_json::Value) -> Self {
        Self {
            held_by,
            raw,
            of_an_older_format: true,
        }
    }
}

/// A scene's fields, as the Loro map holds them: what its creation writes,
/// and what is written only later.
#[derive(Deserialize)]
struct SceneFields {
    name: String,
    /// Written only once the scene is filed.
    folder: Option<String>,
    metadata: MetadataFields,
    /// Never written for an authored graph or particle scene.
    origin: Option<Origin>,
    /// Written for a copy, and for an authored graph or particle scene once its Inputs' default
    /// functions resolve to copies.
    dependencies: Option<Dependencies>,
    #[serde(flatten)]
    source: SourceFields,
}

/// The fields of each kind, told apart by `kind`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SourceFields {
    Graph {
        order: f64,
        /// Not written by 2.0.0-alpha.1.
        #[serde(default)]
        resolution_scale: ResolutionScale,
        nodes: BTreeMap<String, serde_json::Value>,
        wires: BTreeMap<String, WireFields>,
        /// Not written before format 15, nor while the scene holds no renderer.
        #[serde(default)]
        renderer: BTreeMap<String, serde_json::Value>,
    },
    Particles {
        order: f64,
        /// Not written by 2.0.0-alpha.1.
        #[serde(default)]
        resolution_scale: ResolutionScale,
        nodes: BTreeMap<String, serde_json::Value>,
        wires: BTreeMap<String, WireFields>,
        /// Not written before format 15, nor while the scene holds no renderer.
        #[serde(default)]
        renderer: BTreeMap<String, serde_json::Value>,
        dimension: Dimension,
        shape: ParticleShape,
    },
    Switcher(switcher::SwitcherFields),
    File {
        source: CopySource<AssetId>,
    },
    Table(TableFields),
    /// A kind this version does not read: opening the project fails, naming
    /// the scene.
    #[serde(other)]
    Unread,
}

/// An authored scene of `kind`, empty.
pub(super) fn insert_scene(
    doc: &LoroDoc,
    id: SceneId,
    name: &str,
    metadata: &EntryMetadata,
    order: f64,
    kind: AuthoredSceneSpec,
) -> Result<()> {
    let scene = new_scene(doc, id, name, metadata)?;
    if kind == AuthoredSceneSpec::Switcher {
        switcher::write_switcher(&scene)?;
        return scene
            .insert(ORDER, order)
            .internal_context("could not write a scene");
    }
    match kind {
        AuthoredSceneSpec::Graph => scene.insert(KIND, GRAPH),
        AuthoredSceneSpec::Particles(ParticleSceneSettings { dimension, shape }) => {
            let dimension = to_loro(&dimension)?;
            let shape = to_loro(&shape)?;
            scene
                .insert(KIND, PARTICLES)
                .and_then(|()| scene.insert(DIMENSION, dimension))
                .and_then(|()| scene.insert(SHAPE, shape))
        }
        AuthoredSceneSpec::Switcher => Ok(()),
    }
    .and_then(|()| scene.insert(ORDER, order))
    .and_then(|()| scene.insert(RESOLUTION_SCALE, ResolutionScale::ONE.get()))
    .internal_context("could not write a scene")?;
    for child in [NODES, WIRES] {
        scene
            .insert_container(child, LoroMap::new())
            .internal_context("could not write a scene")?;
    }
    Ok(())
}

/// A copy: its UiNodes name it.
pub(super) fn insert_copy(doc: &LoroDoc, id: SceneId, copy: &PortableScene) -> Result<()> {
    let scene = new_scene(doc, id, &copy.name, &copy.metadata)?;
    scene
        .insert(KIND, FILE_SCENE)
        .internal_context("could not write a scene")?;
    write_copy(
        &scene,
        copy.origin.as_ref(),
        &copy.source,
        &copy.dependencies,
    )
}

fn new_scene(doc: &LoroDoc, id: SceneId, name: &str, metadata: &EntryMetadata) -> Result<LoroMap> {
    let scene = doc
        .get_map(SCENES)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a scene to the document")?;
    scene
        .insert(NAME, name)
        .internal_context("could not write a scene")?;
    write_metadata(&child_map_or_inserted(&scene, METADATA)?, metadata)?;
    Ok(scene)
}

/// The shape of the particles of the particle scene `id`.
pub(super) fn set_particle_shape(doc: &LoroDoc, id: SceneId, shape: ParticleShape) -> Result<()> {
    scene(doc, id)?
        .insert(SHAPE, to_loro(&shape)?)
        .internal_context("could not write the shape of a particle scene's particles")
}

/// What the authored scene `id` renders at, times its render size.
pub(super) fn set_scene_resolution_scale(
    doc: &LoroDoc,
    id: SceneId,
    scale: ResolutionScale,
) -> Result<()> {
    scene(doc, id)?
        .insert(RESOLUTION_SCALE, scale.get())
        .internal_context("could not write the resolution scale of a scene")
}

/// Files the scene under `folder`, or at the top.
pub(super) fn set_folder(doc: &LoroDoc, id: SceneId, folder: Option<&str>) -> Result<()> {
    let scene = scene(doc, id)?;
    match folder {
        Some(folder) => scene.insert(FOLDER, folder),
        None => scene.delete(FOLDER),
    }
    .internal_context("could not file a scene")
}

/// What the authored scene `id` depends on: the copies its Inputs' default functions resolve to.
/// Written whole, as a copy's are.
pub(super) fn set_dependencies(
    doc: &LoroDoc,
    id: SceneId,
    dependencies: &Dependencies,
) -> Result<()> {
    scene(doc, id)?
        .insert(DEPENDENCIES, to_loro(dependencies)?)
        .internal_context("could not write a scene")
}

pub(super) fn set_metadata(doc: &LoroDoc, id: SceneId, metadata: &EntryMetadata) -> Result<()> {
    write_metadata(
        &child_map_or_inserted(&scene(doc, id)?, METADATA)?,
        metadata,
    )
}

/// The categories, keywords and description of the scene `id`.
pub(super) fn metadata(doc: &LoroDoc, id: SceneId) -> Result<EntryMetadata> {
    let map = scene_child(doc, id, METADATA)?;
    Ok(from_loro::<MetadataFields>(map.get_deep_value())?.into())
}

/// `metadata` written into the map of a scene's metadata, changing only
/// what differs: a category or a keyword added or removed, the description's
/// text edited where it changed.
fn write_metadata(map: &LoroMap, metadata: &EntryMetadata) -> Result<()> {
    let context = "could not write a scene's metadata";
    for (key, values) in [
        (CATEGORIES, &metadata.categories),
        (KEYWORDS, &metadata.keywords),
    ] {
        let set = child_map_or_inserted(map, key)?;
        for stored in set
            .keys()
            .map(|stored| stored.to_string())
            .collect::<Vec<_>>()
        {
            if !values.contains(&stored) {
                set.delete(&stored).internal_context(context)?;
            }
        }
        for value in values {
            if set.get(value).is_none() {
                set.insert(value, true).internal_context(context)?;
            }
        }
    }
    let description = match map.get(DESCRIPTION) {
        Some(ValueOrContainer::Container(Container::Text(text))) => text,
        _ => map
            .insert_container(DESCRIPTION, LoroText::new())
            .internal_context(context)?,
    };
    (description.update(
        metadata.description.as_deref().unwrap_or(""),
        Default::default(),
    ))
    .internal_context(context)
}

/// What the scene at `id` holds and where it came from replaced: the newer
/// version of its origin. An authored table it was becomes a copy
/// again, its cells gone with its edits.
pub(super) fn update_copy(
    doc: &LoroDoc,
    id: SceneId,
    origin: Option<&Origin>,
    metadata: &EntryMetadata,
    source: &CopySource<AssetId>,
    dependencies: &Dependencies,
) -> Result<()> {
    set_metadata(doc, id, metadata)?;
    let scene = scene(doc, id)?;
    scene
        .insert(KIND, FILE_SCENE)
        .internal_context("could not write a scene")?;
    for table_part in [COLUMNS, COLUMN_ORDER, ROWS, ROW_ORDER] {
        scene
            .delete(table_part)
            .internal_context("could not write a scene")?;
    }
    write_copy(&scene, origin, source, dependencies)
}

/// Written whole: what a new version of the copy holds replaces what it held.
fn write_copy(
    scene: &LoroMap,
    origin: Option<&Origin>,
    source: &CopySource<AssetId>,
    dependencies: &Dependencies,
) -> Result<()> {
    scene
        .insert(ORIGIN, to_loro(&origin)?)
        .internal_context("could not write a scene")?;
    scene
        .insert(DEPENDENCIES, to_loro(dependencies)?)
        .internal_context("could not write a scene")?;
    scene
        .insert(SOURCE, to_loro(source)?)
        .internal_context("could not write a scene")
}

/// Each field of `value` under its own key, so two peers changing different
/// ones both keep theirs; a field holding the same value already is left
/// unwritten, so it is no edit to merge.
fn write_fields<T: Serialize>(map: &LoroMap, value: &T) -> Result<BTreeSet<String>> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(value).internal_context("could not serialize for the document")?
    else {
        return Err(internal_error!(
            "a record of the document does not serialize as a map"
        ));
    };
    let mut written = BTreeSet::new();
    for (key, value) in fields {
        let value = to_loro(&value)?;
        if map
            .get(&key)
            .and_then(|stored| stored.into_value().ok())
            .as_ref()
            != Some(&value)
        {
            map.insert(&key, value)
                .internal_context("could not write to the document")?;
        }
        written.insert(key);
    }
    Ok(written)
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

/// What the field at `path` of `doc`, from its root, is - as far as the merge review tells fields
/// apart. An internal error for a path naming what holds inputs by a malformed key.
pub(super) fn field_at(doc: &LoroDoc, path: &[Index]) -> Result<Field> {
    let keys: Vec<String> = path
        .iter()
        .map(|index| match index {
            Index::Key(key) => key.to_string(),
            Index::Seq(position) => position.to_string(),
            Index::Node(node) => format!("{node:?}"),
        })
        .collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let path_text = keys.join("/");
    match keys.as_slice() {
        [SCENES, scene, NAME] => return Ok(Field::SceneName(scene.parse()?)),
        [SCENES, scene, RESOLUTION_SCALE] => {
            return Ok(Field::SceneResolutionScale(scene.parse()?));
        }
        _ => {}
    }
    // `path[..end]` is the map of `holder`.
    let (mut end, kind, mut holder) = match keys.as_slice() {
        [SCENES, _, WIRES, wire, BRIDGE, step, ..] => {
            let wire = wire_key_input(wire)?;
            (
                6,
                HolderKind::BridgeStep { wire },
                HolderId::Node(step.parse()?),
            )
        }
        [SCENES, _, map, root, ..] => match HolderKind::of_key(map) {
            Some(kind) => (4, kind, kind.holder(root)?),
            None => return Ok(Field::Other(path_text)),
        },
        _ => return Ok(Field::Other(path_text)),
    };
    // One nested in its holder ([`OWNED`]) is named by the id its map holds, not by its path.
    while keys.get(end) == Some(&OWNED) && end + 1 < keys.len() {
        let id_path = [&path[..end + 2], &[Index::Key(OWNED_ID.into())]].concat();
        let Some(ValueOrContainer::Value(LoroValue::String(id))) = doc.get_by_path(&id_path) else {
            return Ok(Field::OfGone(path_text));
        };
        (end, holder) = (end + 2, HolderId::Node(id.parse()?));
    }
    let node = holder.node();
    let field = match (keys.get(end..).unwrap_or_default(), node) {
        ([SLOT_VALUES, input], _) => Field::SlotValue(holder, InputId(input.parse()?)),
        ([switcher::CELL], Some(clip)) if kind == HolderKind::Clip && end == 4 => {
            Field::ClipCell(clip)
        }
        ([POS], Some(node)) => Field::NodePosition(node),
        ([ENABLED], Some(node)) => Field::NodeEnabled(node),
        ([FILTER], Some(node)) => Field::NodeFilter(node),
        ([RESOLUTION_SCALE], Some(node)) => Field::NodeResolutionScale(node),
        ([BAKE_SETTING], Some(node)) => Field::NodeBake(node),
        ([NODE_KIND, key], Some(node)) => Field::NodeKind(node, (*key).to_owned()),
        ([SPLIT_PINS, key], Some(node)) => Field::SplitPin(node, PinAddress::from_key(key)?),
        _ => Field::Other(path_text),
    };
    Ok(field)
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

/// The map under `key` in `parent`, made empty when it has none.
fn child_map_or_inserted(parent: &LoroMap, key: &str) -> Result<LoroMap> {
    match child_map(parent, key) {
        Some(map) => Ok(map),
        None => parent
            .insert_container(key, LoroMap::new())
            .internal_context("could not write a map in the document"),
    }
}

/// A scene's metadata as the Loro map holds it ([`METADATA`]).
#[derive(Deserialize)]
struct MetadataFields {
    categories: BTreeMap<String, bool>,
    keywords: BTreeMap<String, bool>,
    description: String,
}

impl From<MetadataFields> for EntryMetadata {
    /// Categories and keywords come out sorted: the order they were added in
    /// is not stored.
    fn from(fields: MetadataFields) -> Self {
        EntryMetadata {
            categories: fields.categories.into_keys().collect(),
            keywords: fields.keywords.into_keys().collect(),
            description: (!fields.description.is_empty()).then_some(fields.description),
        }
    }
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
                resolution_scale,
                nodes,
                wires,
                renderer,
            } => EntrySource::Graph(stored_graph(
                order,
                resolution_scale,
                nodes,
                wires,
                renderer,
            )?),
            SourceFields::Particles {
                order,
                resolution_scale,
                nodes,
                wires,
                renderer,
                dimension,
                shape,
            } => EntrySource::Particles {
                graph: stored_graph(order, resolution_scale, nodes, wires, renderer)?,
                settings: ParticleSceneSettings { dimension, shape },
            },
            SourceFields::Switcher(switcher) => EntrySource::Switcher(switcher.read()?),
            SourceFields::File { source } => EntrySource::Copy(source),
            SourceFields::Table(table) => EntrySource::AuthoredTable(table.read()?),
            SourceFields::Unread => {
                return Err(user_error!(
                    "the scene '{}' was saved by another version of Coollab, and this one cannot read it",
                    fields.name
                )
                .fix("open the project with the version of Coollab that saved it, remove the scene there, and add it again here"));
            }
        };
        let dependencies = match (&source, fields.dependencies) {
            (EntrySource::Copy(_), Some(dependencies)) => dependencies,
            (EntrySource::Copy(_), None) => {
                return Err(user_error!(
                    "the scene '{}' was saved by another version of Coollab, which did not store what it depends on",
                    fields.name
                )
                .fix("remove it, and place it again from where it came from"));
            }
            // Authored: the copies its Inputs' default functions resolve to, once written.
            (
                EntrySource::Graph(_) | EntrySource::Particles { .. } | EntrySource::Switcher(_),
                dependencies,
            ) => dependencies.unwrap_or_default(),
            (EntrySource::AuthoredTable(_), _) => Dependencies::default(),
        };
        let scene = EntryInProject {
            name: fields.name,
            folder: fields.folder,
            metadata: fields.metadata.into(),
            origin: fields.origin,
            dependencies,
            source,
        };
        stored.insert(id.parse()?, scene);
    }
    Ok(stored)
}

/// An authored scene's graph, as its fields hold it.
fn stored_graph(
    order: f64,
    resolution_scale: ResolutionScale,
    nodes: BTreeMap<String, serde_json::Value>,
    wires: BTreeMap<String, WireFields>,
    renderer: BTreeMap<String, serde_json::Value>,
) -> Result<StoredGraph> {
    let mut held = parse_held(renderer, &wires)?;
    let mut stored_wires = BTreeSet::new();
    let mut conversions = BTreeMap::new();
    for (key, fields) in wires {
        let (wire, conversion) = parse_wire(&key, fields)?;
        stored_wires.insert(wire);
        conversions.extend(conversion.map(|conversion| (wire.to, conversion)));
    }
    let mut nodes = parse_keys(nodes)?;
    nodes::nest_flat_owned(&mut nodes, &stored_wires);
    // Held anew since, by a newer build: the newer is kept.
    for (id, flat) in nodes::take_flat_held(&mut nodes) {
        held.entry(id).or_insert(flat);
    }
    Ok(StoredGraph {
        order,
        resolution_scale,
        nodes,
        wires: stored_wires,
        conversions,
        held,
    })
}

/// What the graph `scene` holds off its canvas, as a document of format 15 or newer stores it:
/// what a document of format 14 or older stores on its canvas is read with the whole graph.
// TODO(Serialization) read only the bridges of the wires touched: a touched wire reads the map of
// every wire of its scene here, though `GraphSource::set_held` keeps whatever is unchanged.
pub(super) fn held_read(doc: &LoroDoc, scene: SceneId) -> Result<BTreeMap<NodeId, StoredHeld>> {
    let renderer = match self::scene(doc, scene)?.get(RENDERER) {
        Some(ValueOrContainer::Container(Container::Map(map))) => from_loro(map.get_deep_value())?,
        Some(_) => {
            return Err(internal_error!(
                "the renderer of scene {scene} is not a map"
            ));
        }
        None => BTreeMap::new(),
    };
    let wires: BTreeMap<String, WireFields> =
        from_loro(scene_child(doc, scene, WIRES)?.get_deep_value())?;
    parse_held(renderer, &wires)
}

/// What a graph holds off its canvas: its renderer, held in `renderer`, and the steps of the
/// bridge of each of `wires`.
fn parse_held(
    renderer: BTreeMap<String, serde_json::Value>,
    wires: &BTreeMap<String, WireFields>,
) -> Result<BTreeMap<NodeId, StoredHeld>> {
    let mut held = BTreeMap::new();
    for (id, raw) in renderer {
        held.insert(id.parse()?, StoredHeld::new(HeldBy::Renderer, raw));
    }
    for (key, fields) in wires {
        let wire = wire_key_input(key)?;
        for (id, raw) in &fields.bridge {
            let hop = (raw.get(HOP).and_then(serde_json::Value::as_u64))
                .and_then(|hop| u8::try_from(hop).ok())
                .with_internal_context(|| format!("step {id} of a bridge holds no hop"))?;
            let held_by = HeldBy::BridgeStep { wire, hop };
            held.insert(id.parse()?, StoredHeld::new(held_by, raw.clone()));
        }
    }
    Ok(held)
}

fn scene(doc: &LoroDoc, id: SceneId) -> Result<LoroMap> {
    child_map(&doc.get_map(SCENES), &id.to_string())
        .with_internal_context(|| format!("scene {id} is not in the document"))
}

fn scene_child(doc: &LoroDoc, id: SceneId, child: &str) -> Result<LoroMap> {
    child_map(&scene(doc, id)?, child)
        .with_internal_context(|| format!("scene {id} in the document has no {child}"))
}

/// The map keyed `key` in the map `container` of the scene `scene`.
fn child_of(doc: &LoroDoc, scene: SceneId, container: &str, key: &str) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, container)?, key)
        .with_internal_context(|| format!("{key} is not in the {container} of scene {scene}"))
}

/// A new empty map keyed `key` in the map `container` of the scene `scene`.
fn insert_child(doc: &LoroDoc, scene: SceneId, container: &str, key: &str) -> Result<LoroMap> {
    (scene_child(doc, scene, container)?)
        .insert_container(key, LoroMap::new())
        .with_internal_context(|| {
            format!("could not add {key} to the {container} of scene {scene}")
        })
}

/// Removes what is keyed `key` in the map `container` of the scene `scene`.
fn remove_child(doc: &LoroDoc, scene: SceneId, container: &str, key: &str) -> Result<()> {
    (scene_child(doc, scene, container)?)
        .delete(key)
        .with_internal_context(|| {
            format!("could not remove {key} from the {container} of scene {scene}")
        })
}

/// `map`, a map of the document keyed by ids as text, keyed by the ids.
fn parse_keys<K, V>(map: BTreeMap<String, V>) -> Result<BTreeMap<K, V>>
where
    K: FromStr + Ord,
    utils::Error: From<K::Err>,
{
    (map.into_iter())
        .map(|(key, value)| Ok((key.parse()?, value)))
        .collect()
}

fn child_map(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(child)) => Some(child),
        _ => None,
    }
}

fn child_list(map: &LoroMap, key: &str) -> Option<LoroMovableList> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::MovableList(child)) => Some(child),
        _ => None,
    }
}

fn parse_id(id: &str) -> Result<u64> {
    id.parse()
        .with_internal_context(|| format!("'{id}' in the document is not an id"))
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
    use super::nodes::node;
    use super::*;
    use crate::document::{Owner, QualityTrade, StoredKind, WireInto, input_id};
    use egui::Pos2;
    use egui_noodle::{OutPin, OutputId};
    use slots::SlotId;
    use slots::prelude::{BoolValue, Value};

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
        insert_scene(
            &doc,
            SceneId::from_raw(2),
            "Scene 1",
            &EntryMetadata::default(),
            0.0,
            AuthoredSceneSpec::Graph,
        )
        .unwrap();

        assert!(scenes(&doc).is_err());
    }

    /// 2.0.0-alpha.1 wrote no resolution scale, of a scene or of a UiNode, nor a bake setting
    /// (reports 2026-12-10-92ae910c, 2026-12-10-29b12437).
    #[test]
    fn a_scene_and_a_node_from_before_the_resolution_scale_read_at_their_defaults() {
        let doc = LoroDoc::new();
        let id = SceneId::from_raw(1);
        insert_scene(
            &doc,
            id,
            "Scene 1",
            &EntryMetadata::default(),
            0.0,
            AuthoredSceneSpec::Graph,
        )
        .unwrap();
        let node_id = "1:1".parse::<NodeId>().unwrap();
        let kind = StoredKind::placing_scene(SceneId::from_raw(2));
        insert_node(&doc, id, node_id, &kind, Pos2::ZERO).unwrap();
        scene(&doc, id).unwrap().delete(RESOLUTION_SCALE).unwrap();
        let stored_node =
            node(&doc, id, &StoredAt::root(HolderKind::Node, node_id.into())).unwrap();
        stored_node.delete(RESOLUTION_SCALE).unwrap();
        stored_node.delete(BAKE_SETTING).unwrap();

        let scenes = scenes(&doc).unwrap();
        let EntrySource::Graph(graph) = &scenes[&id].source else {
            panic!("a graph scene reads as a graph");
        };
        assert!(graph.resolution_scale.is_one());
        let node = parse_node(node_read(&doc, id, node_id).unwrap().unwrap()).unwrap();
        assert_eq!(node.quality, QualityTrade::default());
    }

    /// A particle scene's renderer and a step of a wire's bridge as a document of format 14 stored
    /// them - UiNodes of the canvas, each with its owner - are read held off the canvas, what is
    /// set on them kept, stored where they are.
    #[test]
    fn what_a_document_of_format_14_held_on_its_canvas_is_read_held_off_it() {
        let doc = LoroDoc::new();
        let id = SceneId::from_raw(1);
        insert_scene(
            &doc,
            id,
            "Scene 1",
            &EntryMetadata::default(),
            0.0,
            AuthoredSceneSpec::Graph,
        )
        .unwrap();
        let [source, target, renderer, step] =
            ["1:1", "1:2", "1:3", "1:4"].map(|id| id.parse::<NodeId>().unwrap());
        let kind = StoredKind::placing_scene(SceneId::from_raw(2));
        for node_id in [source, target, renderer, step] {
            insert_node(&doc, id, node_id, &kind, Pos2::ZERO).unwrap();
        }
        let wire = Wire {
            from: OutPin {
                node: source,
                output: OutputId(0),
            },
            to: InPin {
                node: target,
                input: input_id("shape"),
            },
        };
        add_wire(&doc, id, wire).unwrap();
        let owners = [
            (renderer, Owner::Held(HeldBy::Renderer)),
            (
                step,
                Owner::Held(HeldBy::BridgeStep {
                    wire: WireInto {
                        node: target,
                        input: SlotId::new("shape").unwrap(),
                    },
                    hop: 0,
                }),
            ),
        ];
        let set = Value::Bool(BoolValue(true));
        for (node_id, owner) in owners {
            let at = StoredAt::root(HolderKind::Node, node_id.into());
            let stored = node(&doc, id, &at).unwrap();
            stored
                .insert(OWNER, to_loro(&Some(owner)).unwrap())
                .unwrap();
            set_slot_value(&doc, id, &at, InputId(7), Some(&set)).unwrap();
        }

        let scenes = scenes(&doc).unwrap();
        let EntrySource::Graph(graph) = &scenes[&id].source else {
            panic!("a graph scene reads as a graph");
        };
        assert_eq!(
            graph.nodes.keys().copied().collect::<Vec<_>>(),
            [source, target]
        );
        assert_eq!(graph.held[&renderer].held_by, HeldBy::Renderer);
        assert_eq!(
            graph.held[&step].held_by,
            HeldBy::BridgeStep {
                wire: wire.to,
                hop: 0
            }
        );
        for held in graph.held.values() {
            assert!(held.of_an_older_format);
            let node = parse_node(held.raw.clone()).unwrap();
            assert_eq!(node.slot_values.get(&InputId(7)), Some(&set));
        }
    }

    /// A copy says what it depends on, and names its modules by paths an import could spell:
    /// neither is made up when it does not.
    #[test]
    fn a_copy_lacking_its_dependencies_or_naming_a_bad_module_is_an_error() {
        let module = |text: &str| PortableScene {
            name: "base".to_owned(),
            origin: None,
            metadata: EntryMetadata::default(),
            source: CopySource::Module(coollab_formats::ModuleText {
                text: text.into(),
                dimension: None,
            }),
            dependencies: Dependencies::default(),
        };
        let id = SceneId::from_raw(1);
        let doc = LoroDoc::new();
        insert_copy(&doc, id, &module("fn base() {}")).unwrap();
        assert!(scenes(&doc).is_ok());

        scene(&doc, id).unwrap().delete(DEPENDENCIES).unwrap();
        assert!(scenes(&doc).is_err());

        let named_badly: serde_json::Value = serde_json::json!({
            "default_functions": {},
            "modules": {"User::base": "1"},
        });
        let named_badly: LoroValue = serde_json::from_value(named_badly).unwrap();
        scene(&doc, id)
            .unwrap()
            .insert(DEPENDENCIES, named_badly)
            .unwrap();
        assert!(scenes(&doc).is_err());
    }
}
