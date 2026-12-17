//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and writes it to the Loro document, which records it for
//! undo and for peers. Commands decompose what the user asked for into edits;
//! see `command` and `177-Command and Edit.md`.

use super::store::{HolderKind, StoredAt};
use super::{
    Asset, AssetId, AudioSource, AuthoredSceneSpec, ControllerMapping, Dependencies, Document,
    GridCell, HolderId, MappingId, NodeId, Origin, Person, PinAddress, PortableScene, SceneId,
    StoredKind, TableAt, store,
};
use crate::document::HeldBy;
use compiler::BakeSetting;
use compiler::particles::ParticleFilter;
use compiler::particles::ParticleShape;
use control::{ControlChangeId, Reading};
use coollab_formats::{GridColumnId, LayerId};
use coollab_scenes::{CopySource, SceneCopySource};
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use runtime::operations::prelude::WhileHidden;
use runtime::{ColumnId, PlaybackSpeed};
use scene_format::EntryMetadata;
use slots::prelude::Value;
use slots::{Conversion, ResolutionScale, SlotId, SlotPath};
use std::collections::BTreeMap;
use table::{AuthoredTable, Column, Row, RowId, RowsLocation, TableSource};
use utils::{OptionExt, Result, internal_error};

/// An atomic change to the document. Kept few: anything a command wants to
/// do to the model is a sequence of these.
///
/// The preconditions are the command's to meet, and breaking one is a bug in
/// the command, reported as an internal error rather than silently fixed up:
/// a wire is added into an input only once the input is free - every input
/// holds one wire in Coollab, and a second would replace the first - and only
/// between two UiNodes of one scene.
#[derive(Clone, Debug)]
pub enum Edit {
    /// An empty authored scene, after every other.
    AddScene {
        id: SceneId,
        name: String,
        spec: AuthoredSceneSpec,
        metadata: EntryMetadata,
    },
    /// A scene of any kind, with everything in it.
    RemoveScene(SceneId),
    RenameScene {
        id: SceneId,
        name: String,
    },
    /// A copy: of a library entry, of a file imported, of a built-in
    /// scene. The assets it reads must be there: what it runs is derived from
    /// them - with no file read, so it is cheap.
    AddCopy {
        id: SceneId,
        scene: PortableScene,
    },
    /// What the scene holds, where it came from and its metadata replaced,
    /// its name and folder kept: the newer version of its origin.
    UpdateCopy {
        id: SceneId,
        origin: Option<Origin>,
        metadata: EntryMetadata,
        source: CopySource<AssetId>,
        dependencies: Dependencies,
    },
    /// Its file must already be where `asset` says: an edit never touches a
    /// file, so undoing one leaves the files as they are.
    AddAsset {
        id: AssetId,
        asset: Asset,
    },
    UpdateAsset {
        id: AssetId,
        asset: Asset,
    },
    RemoveAsset(AssetId),
    /// An authored table, with its cells.
    AddTable {
        id: SceneId,
        name: String,
        origin: Option<Origin>,
        metadata: EntryMetadata,
        table: AuthoredTable,
    },
    /// The scene, a table read from a CSV, becomes an authored table holding
    /// `table`: its name, folder, metadata and origin kept.
    MakeTable {
        id: SceneId,
        table: AuthoredTable,
    },
    /// A column of the authored table `scene`, at `at` among its columns.
    AddColumn {
        scene: SceneId,
        column: Column,
        at: usize,
    },
    /// The name, ValueType, alpha and role of the column `column.id`.
    SetColumn {
        scene: SceneId,
        column: Column,
    },
    /// Its cells stay in the rows, ignored, for an undo to find.
    RemoveColumn {
        scene: SceneId,
        column: ColumnId,
    },
    /// The table the UiNode `node` holds for its Table input `slot`, read while nothing is wired
    /// into it, holding `table`: the rows the input declares, made when the UiNode is placed
    /// (`Document::edits_holding_node_tables`), or a pasted UiNode's. Recompiles nothing.
    AddNodeTable {
        node: NodeId,
        slot: SlotPath,
        table: AuthoredTable,
    },
    AddRow {
        table: TableAt,
        row: Row,
        index: usize,
    },
    RemoveRow {
        table: TableAt,
        row: RowId,
    },
    /// One cell, as text; `None` puts it back to its column's start.
    /// Recompiles nothing: the executable reads the cells by the table's
    /// version.
    SetCell {
        table: TableAt,
        row: RowId,
        column: ColumnId,
        text: Option<String>,
    },
    /// Who the session `session` is: what its first commit says.
    RecordSession {
        session: String,
        person: Person,
    },
    /// The person on `machine_id`, named `person`, misses the linked file of
    /// `asset`; `None` when they found it again.
    SetMissing {
        asset: AssetId,
        machine_id: String,
        person: Option<String>,
    },
    /// Files the scene, of any kind, under `folder`: what folders are for
    /// the user - `"Clips/Day 1"`. `None` files it at the top.
    SetFolder {
        scene: SceneId,
        folder: Option<String>,
    },
    /// What the authored graph, particle scene or Switcher depends on: the copies its Inputs' or
    /// its layers' default functions resolve to (`Document::owned_entry_copy_edits`).
    SetDependencies {
        scene: SceneId,
        dependencies: Dependencies,
    },
    /// Replaces what tells the user what the scene, of any kind, is for.
    SetMetadata {
        scene: SceneId,
        metadata: EntryMetadata,
    },
    /// The shape the particles of the particle scene have for its physics,
    /// which its renderers draw by default. Recompiles it.
    SetParticleShape {
        scene: SceneId,
        shape: ParticleShape,
    },
    /// What the authored scene renders at, times its render size
    /// (`UiGraph::resolution_scale`). Recompiles it.
    SetSceneResolutionScale {
        scene: SceneId,
        scale: ResolutionScale,
    },
    /// The UiNode arrives isolated, at its inputs' defaults - those of a graph
    /// scene copied from its Inputs onto its slot values
    /// (`Document::defaults_copied_onto`): its wires and the values set on
    /// it later are separate edits. A user error when it places, directly or
    /// through others, the scene it is added to.
    AddNode {
        id: NodeId,
        scene: SceneId,
        kind: StoredKind,
        pos: Pos2,
    },
    /// A UiNode `owner` holds as the function of its input `input`, from its output `output`:
    /// nested in its owner, which it goes with, and wired into it by being held there. Its scene's
    /// defaults copied as `AddNode` copies them. Recompiles.
    AddOwned {
        id: NodeId,
        owner: HolderId,
        input: SlotId,
        output: OutputId,
        kind: StoredKind,
        values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    },
    /// A placement the graph `scene` holds off its canvas, by `held_by`: the renderer of its
    /// particle scene, or a step of a wire's bridge, which goes with the wire. Its scene's
    /// defaults copied as `AddNode` copies them. Recompiles.
    AddHeld {
        id: NodeId,
        scene: SceneId,
        held_by: HeldBy<InPin<NodeId>>,
        kind: StoredKind,
    },
    /// With what is nested in it, and every wire touching it, those the graph hides included -
    /// into an input the UiNode lost. A Switcher's clip, or a placement nested in a clip or a layer, goes
    /// with what is nested in it, and the mappings onto them.
    RemoveNode(NodeId),
    /// The wire's input must be free. `conversion` is stored on it: the one of the wire it copies,
    /// or for a new one what connecting it stores (`Document::conversion_on_plugging`).
    AddWire {
        wire: Wire<NodeId>,
        conversion: Option<Conversion>,
    },
    RemoveWire(Wire<NodeId>),
    /// The wire into `wire.to`, which must hold one, comes from `wire.from`
    /// from now on: changed in place, its conversion kept, so a peer's
    /// change to that conversion meanwhile holds.
    Rewire(Wire<NodeId>),
    /// The placement `id`, nested in an input, feeds it from its output `output` from now on, as
    /// `Rewire` moves a wire's source. Recompiles.
    SetOwnedOutput {
        id: NodeId,
        output: OutputId,
    },
    /// The conversion chosen on the wire into `to`, which must hold one;
    /// `None` puts each part back to its default. Recompiles: the
    /// conversion is compiled into the graph.
    SetWireConversion {
        to: InPin<NodeId>,
        conversion: Option<Conversion>,
    },
    MoveNode {
        id: NodeId,
        to: Pos2,
    },
    /// Replaces what the UiNode is - everything authored on it besides its
    /// position and the values set on its inputs, which it keeps, a graph
    /// scene it places anew adding its Inputs' defaults where none is set
    /// (`Document::defaults_copied_onto`): those change
    /// through `SetSlotValue` only. One variant covers every authored field,
    /// present and future. A user error when it places, directly or through
    /// others, the scene it is in.
    SetKind {
        id: NodeId,
        kind: StoredKind,
    },
    /// The value of one of the UiNode's inputs; `None` puts it back to its
    /// default. Recompiles nothing - a slot value is not part of what the
    /// UiNode compiles to - but on a compile-time input (a rule's
    /// `drive_<role>` toggle), whose value is. Whether the value fits the input
    /// is the command's to check - after a reload the input may be gone while
    /// the value stays.
    SetSlotValue {
        id: HolderId,
        input: InputId,
        value: Option<Value>,
    },
    /// Whether the UiNode takes part in its scene: a disabled rule or Table
    /// of particles is left out of its particle system, kept with its
    /// wiring.
    /// Recompiles.
    SetEnabled {
        id: NodeId,
        enabled: bool,
    },
    /// The values the default of the input a placement feeds sets on its inputs
    /// (`scene_format::ScenePlacement::values_set_by_owner`), which a UiNode pasted keeps.
    /// Recompiles.
    SetValuesSetByOwner {
        id: NodeId,
        values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    },
    /// Which particles a rule's stages run on, or a renderer draws.
    /// Recompiles.
    SetFilter {
        id: NodeId,
        filter: ParticleFilter<NodeId>,
    },
    /// What the UiNode places renders at, times the graph's render size
    /// (`QualityTrade::resolution_scale`). Recompiles.
    SetResolutionScale {
        id: NodeId,
        scale: ResolutionScale,
    },
    /// Whether a function the UiNode outputs is read baked
    /// (`QualityTrade::bake`). Recompiles.
    SetBake {
        id: NodeId,
        bake: BakeSetting,
    },
    /// Whether one of the UiNode's Bundle pins is split into its members'
    /// pins. The wires into or out of its members are separate edits.
    SetSplit {
        id: NodeId,
        pin: PinAddress,
        split: bool,
    },
    /// A clip of the Switcher `scene`, placing `kind`, in `cell`. The cell may hold one already,
    /// as a merge of two sessions makes it: the commands keep it from. Its scene's defaults copied
    /// as `AddNode` copies them. A user error when it places, directly or through others, the
    /// Switcher itself.
    AddClip {
        id: NodeId,
        scene: SceneId,
        cell: GridCell,
        kind: StoredKind,
    },
    /// The clip `id` moved to `to`, a cell of its Switcher.
    MoveClip {
        id: NodeId,
        to: GridCell,
    },
    /// What the clip `id` does while its layer shows another: `None` for its Switcher's default.
    SetClipWhileHidden {
        id: NodeId,
        while_hidden: Option<WhileHidden>,
    },
    /// An empty layer of the Switcher `scene`, stacked at `order`: nothing nested in it, so it
    /// shows nothing until its blend is nested.
    AddLayer {
        scene: SceneId,
        id: LayerId,
        name: String,
        order: f64,
    },
    /// With its clips, what is nested in it and in them, and the mappings onto them.
    RemoveLayer(LayerId),
    /// Where the layer `id` stacks: the lowest at the bottom.
    SetLayerOrder {
        id: LayerId,
        order: f64,
    },
    RenameLayer {
        id: LayerId,
        name: String,
    },
    /// A column of the Switcher `scene`, named `name` (`None` shows its number), at `order`:
    /// the columns sit by increasing order, the lowest on the left.
    AddGridColumn {
        scene: SceneId,
        id: GridColumnId,
        name: Option<String>,
        order: f64,
    },
    /// A column of the Switcher `scene`, which must hold no clip.
    RemoveGridColumn {
        scene: SceneId,
        id: GridColumnId,
    },
    /// Where the column `id` of the Switcher `scene` sits: the lowest on the left.
    SetGridColumnOrder {
        scene: SceneId,
        id: GridColumnId,
        order: f64,
    },
    /// The name of the column `id` of the Switcher `scene`; `None` shows its number.
    RenameGridColumn {
        scene: SceneId,
        id: GridColumnId,
        name: Option<String>,
    },
    /// What a clip of the Switcher `scene` setting none does while its layer shows another.
    SetDefaultWhileHidden {
        scene: SceneId,
        while_hidden: WhileHidden,
    },
    /// A control mapped onto a value. Recompiles nothing.
    AddControllerMapping {
        id: MappingId,
        mapping: ControllerMapping,
    },
    /// Replaces the mapping `id`, which must be there: its range, its
    /// takeover or its action edited. Recompiles nothing.
    SetControllerMapping {
        id: MappingId,
        mapping: ControllerMapping,
    },
    RemoveControllerMapping(MappingId),
    /// How `control`'s messages are read, for every mapping of it. Recompiles nothing.
    SetControlReading {
        control: ControlChangeId,
        reading: Reading,
    },
    /// How fast the preview plays the project. Recompiles nothing.
    SetPlaybackSpeed(PlaybackSpeed),
    /// Where the audio the project's scenes hear comes from. Recompiles nothing.
    SetAudioSource(AudioSource),
}

impl Edit {
    pub fn apply(self, document: &mut Document) -> Result<()> {
        let loro = &document.loro;
        let scene_of = |id: NodeId, doing: &str| {
            document
                .scene_of(id)
                .with_internal_context(|| format!("{doing} node {id}, which is in no scene"))
        };
        let scene_holding = |table: &TableAt| {
            (document.scene_holding(table))
                .with_internal_context(|| format!("editing {table}, which is in no scene"))
        };
        let verify_scene = |id: SceneId, doing: &str| {
            document
                .scene(id)
                .with_internal_context(|| format!("{doing} scene {id}, which is not there"))
        };
        let verify_graph = |id: SceneId, doing: &str| {
            verify_scene(id, doing)?
                .graph_source()
                .with_internal_context(|| format!("{doing} scene {id}, which is not a graph"))
        };
        let verify_switcher = |id: SceneId, doing: &str| {
            verify_scene(id, doing)?
                .switcher_source()
                .with_internal_context(|| format!("{doing} scene {id}, which is not a Switcher"))
        };
        let verify_cell = |scene: SceneId, cell: GridCell, doing: &str| {
            if !verify_switcher(scene, doing)?.has_cell(cell) {
                return Err(internal_error!(
                    "{doing} scene {scene}, which has no cell of layer {} and column {}",
                    cell.layer,
                    cell.column
                ));
            }
            Ok(())
        };
        let verify_column = |scene: SceneId, column: GridColumnId, doing: &str| {
            let switcher = verify_switcher(scene, doing)?;
            if switcher.settings.column_index(column).is_none() {
                return Err(internal_error!(
                    "{doing} scene {scene}, which has no column {column}"
                ));
            }
            Ok(switcher)
        };
        // Where the clip `id` is stored, and its scene.
        let verify_clip = |id: NodeId, doing: &str| {
            let (scene, at) = document.stored_at(id)?;
            if at.kind != HolderKind::Clip || !at.inputs.is_empty() {
                return Err(internal_error!("{doing} node {id}, which is no clip"));
            }
            Ok((scene, at))
        };
        // Where the layer `id` is stored, and its scene.
        let verify_layer = |id: LayerId, doing: &str| {
            let scene = (document.scene_of(id))
                .with_internal_context(|| format!("{doing} layer {id}, which is in no scene"))?;
            verify_switcher(scene, doing)?;
            Ok::<_, utils::Error>((scene, StoredAt::root(HolderKind::Layer, id.into())))
        };
        // Where an authored table is stored: a UiNode's, in its holder's map.
        let stored_table = |table: &TableAt| -> Result<(SceneId, Option<StoredAt>)> {
            match table {
                TableAt::Scene(_) => Ok((scene_holding(table)?, None)),
                TableAt::NodeInput { node, .. } => {
                    let (scene, at) = document.stored_at(*node)?;
                    Ok((scene, Some(at)))
                }
            }
        };
        let verify_table = |id: SceneId, doing: &str| {
            verify_scene(id, doing)?
                .table()
                .with_internal_context(|| format!("{doing} scene {id}, which is not a table"))
        };
        let verify_authored_table = |table: &TableAt, doing: &str| {
            document
                .authored_table(table)
                .with_internal_context(|| format!("{doing} {table}, which is not there"))
        };
        let verify_assets = |source: &CopySource<AssetId>, doing: &str| match source
            .files_by_name()
            .map(|(_, asset)| asset)
            .find(|asset| !document.assets.contains_key(asset))
        {
            Some(missing) => Err(internal_error!(
                "{doing} a scene reading asset {missing}, which is not there"
            )),
            None => Ok(()),
        };
        match self {
            Edit::AddScene {
                id,
                name,
                spec,
                metadata,
            } => {
                if document.contains_scene(id) {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                store::insert_scene(
                    loro,
                    id,
                    &name,
                    &metadata,
                    document.next_scene_order(),
                    spec,
                )?;
            }
            Edit::RemoveScene(id) => {
                verify_scene(id, "removing")?;
                // Its UiNodes go with it, and the mappings onto them with them.
                for mapping in (document)
                    .controller_mappings_targeting(|node| document.scene_of(node) == Some(id))
                {
                    store::remove_controller_mapping(loro, mapping)?;
                }
                store::remove_scene(loro, id)?;
            }
            Edit::RenameScene { id, name } => {
                verify_scene(id, "renaming")?;
                store::rename_scene(loro, id, &name)?;
            }
            Edit::AddCopy { id, scene } => {
                if document.contains_scene(id) {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                verify_assets(&scene.source, "adding")?;
                store::insert_copy(loro, id, &scene)?;
            }
            Edit::UpdateCopy {
                id,
                origin,
                metadata,
                source,
                dependencies,
            } => {
                if verify_scene(id, "updating")?.authored_spec().is_some() {
                    return Err(internal_error!("updating scene {id}, which is no copy"));
                }
                verify_assets(&source, "updating")?;
                store::update_copy(loro, id, origin.as_ref(), &metadata, &source, &dependencies)?;
            }
            Edit::AddAsset { id, asset } => {
                if document.assets.contains_key(&id) {
                    return Err(internal_error!("adding asset {id}, which is already there"));
                }
                store::insert_asset(loro, id, &asset)?;
            }
            Edit::UpdateAsset { id, asset } => {
                if !document.assets.contains_key(&id) {
                    return Err(internal_error!("updating asset {id}, which is not there"));
                }
                store::update_asset(loro, id, &asset)?;
            }
            Edit::RemoveAsset(id) => {
                if !document.assets.contains_key(&id) {
                    return Err(internal_error!("removing asset {id}, which is not there"));
                }
                store::remove_asset(loro, id)?;
            }
            Edit::AddTable {
                id,
                name,
                origin,
                metadata,
                table,
            } => {
                if document.contains_scene(id) {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                store::insert_table_scene(loro, id, &name, &metadata, origin.as_ref(), &table)?;
            }
            Edit::MakeTable { id, table } => {
                let reads_a_csv = matches!(
                    verify_scene(id, "making a table of")?.copy_source(),
                    Some(CopySource::Scene(SceneCopySource::Table(TableSource {
                        rows: RowsLocation::Csv(_),
                        ..
                    })))
                );
                if !reads_a_csv {
                    return Err(internal_error!(
                        "making an authored table of scene {id}, which reads no CSV"
                    ));
                }
                store::convert_to_authored_table(loro, id, &table)?;
            }
            Edit::AddColumn { scene, column, at } => {
                let table = verify_table(scene, "adding a column to")?;
                if at > table.columns.len() || has_column(table, column.id) {
                    return Err(internal_error!(
                        "adding column {} at {at} to table {scene}, which has it or fewer columns",
                        column.id
                    ));
                }
                store::add_column(loro, scene, &column, at)?;
            }
            Edit::SetColumn { scene, column } => {
                if !has_column(verify_table(scene, "declaring a column of")?, column.id) {
                    return Err(missing_column(&TableAt::Scene(scene), column.id));
                }
                store::set_column(loro, scene, &column)?;
            }
            Edit::RemoveColumn { scene, column } => {
                if !has_column(verify_table(scene, "removing a column of")?, column) {
                    return Err(missing_column(&TableAt::Scene(scene), column));
                }
                store::remove_column(loro, scene, column)?;
            }
            Edit::AddNodeTable { node, slot, table } => {
                let (scene, at) = document.stored_at(node)?;
                let held = TableAt::NodeInput {
                    node,
                    slot: slot.clone(),
                };
                if document.authored_table(&held).is_some() {
                    return Err(internal_error!("adding {held}, which is already there"));
                }
                store::insert_node_table(loro, scene, &at, &slot, &table)?;
            }
            Edit::AddRow {
                table: at_table,
                row,
                index,
            } => {
                let table = verify_authored_table(&at_table, "adding a row to")?;
                if index > table.rows.len() || has_row(table, row.id) {
                    return Err(internal_error!(
                        "adding row {} at {index} to {at_table}, which has it or fewer rows",
                        row.id
                    ));
                }
                let (scene, holder) = stored_table(&at_table)?;
                let stored = store::table_map(loro, scene, &at_table, holder.as_ref())?;
                store::insert_row(&stored, &row, index)?;
            }
            Edit::RemoveRow {
                table: at_table,
                row,
            } => {
                if !has_row(verify_authored_table(&at_table, "removing a row of")?, row) {
                    return Err(missing_row(&at_table, row));
                }
                let (scene, holder) = stored_table(&at_table)?;
                let stored = store::table_map(loro, scene, &at_table, holder.as_ref())?;
                store::remove_row(&stored, row)?;
            }
            Edit::SetCell {
                table: at_table,
                row,
                column,
                text,
            } => {
                let table = verify_authored_table(&at_table, "setting a cell of")?;
                if !has_row(table, row) {
                    return Err(missing_row(&at_table, row));
                }
                if !has_column(table, column) {
                    return Err(missing_column(&at_table, column));
                }
                let (scene, holder) = stored_table(&at_table)?;
                let stored = store::table_map(loro, scene, &at_table, holder.as_ref())?;
                store::set_cell(&stored, row, column, text.as_deref())?;
            }
            Edit::RecordSession { session, person } => {
                store::insert_session(loro, &session, &person)?;
            }
            Edit::SetMissing {
                asset,
                machine_id,
                person,
            } => {
                store::set_missing(loro, asset, &machine_id, person.as_deref())?;
            }
            Edit::SetFolder { scene, folder } => {
                verify_scene(scene, "filing")?;
                store::set_folder(loro, scene, folder.as_deref())?;
            }
            Edit::SetDependencies {
                scene,
                dependencies,
            } => {
                let resolving = verify_scene(scene, "resolving the defaults of")?;
                if resolving.graph_source().is_none() && resolving.switcher_source().is_none() {
                    return Err(internal_error!(
                        "resolving the defaults of scene {scene}, which is no graph nor Switcher"
                    ));
                }
                store::set_dependencies(loro, scene, &dependencies)?;
            }
            Edit::SetMetadata { scene, metadata } => {
                verify_scene(scene, "describing")?;
                store::set_metadata(loro, scene, &metadata)?;
            }
            Edit::SetParticleShape { scene, shape } => {
                if !verify_scene(scene, "shaping the particles of")?.is_particle_scene() {
                    return Err(internal_error!(
                        "shaping the particles of scene {scene}, which is no particle scene"
                    ));
                }
                store::set_particle_shape(loro, scene, shape)?;
            }
            Edit::SetSceneResolutionScale { scene, scale } => {
                verify_graph(scene, "setting the resolution scale of")?;
                store::set_scene_resolution_scale(loro, scene, scale)?;
            }
            Edit::AddNode {
                id,
                scene,
                kind,
                pos,
            } => {
                verify_graph(scene, "adding a node to")?;
                add_placing(document, (scene, id), &kind, || {
                    store::insert_node(loro, scene, id, &kind, pos)?;
                    Ok(StoredAt::root(HolderKind::Node, id.into()))
                })?;
            }
            Edit::AddOwned {
                id,
                owner,
                input,
                output,
                kind,
                values_set_by_owner,
            } => {
                let (scene, owner) = document.stored_at(owner)?;
                verify_scene(scene, "adding a node to")?
                    .authored_spec()
                    .with_internal_context(|| {
                        format!("adding a node to scene {scene}, which is not authored")
                    })?;
                add_placing(document, (scene, id), &kind, || {
                    store::insert_owned(
                        loro,
                        scene,
                        &owner,
                        &input,
                        id,
                        output,
                        &kind,
                        &values_set_by_owner,
                    )?;
                    Ok(owner.nested_in(&input))
                })?;
            }
            Edit::AddHeld {
                id,
                scene,
                held_by,
                kind,
            } => {
                let graph = verify_graph(scene, "holding a node in")?;
                if let HeldBy::BridgeStep { wire, .. } = held_by
                    && !graph.stored_wires.iter().any(|stored| stored.to == wire)
                {
                    return Err(internal_error!(
                        "adding a step to the bridge of the wire into node {}, which holds none",
                        wire.node
                    ));
                }
                add_placing(document, (scene, id), &kind, || {
                    store::insert_held(loro, scene, id, held_by, &kind)
                })?;
            }
            Edit::RemoveNode(id) if document.switcher_source_of(id).is_some() => {
                let (scene, at) = document.stored_at(id)?;
                document.remove_mappings_onto(&document.nested_in(id))?;
                store::remove_node(loro, scene, &at)?;
            }
            Edit::RemoveNode(id) => {
                let (scene, at) = document.stored_at(id)?;
                let graph = verify_graph(scene, "removing a node from")?;
                // Those it holds go with it, and their mappings with them.
                let removed = document.nested_in(id);
                let is_removed = |node: NodeId| removed.contains(&node.into());
                for wire in &graph.stored_wires {
                    if is_removed(wire.from.node) || is_removed(wire.to.node) {
                        store::remove_wire(loro, scene, *wire)?;
                    }
                }
                for mapping in
                    document.controller_mappings_targeting(|holder| removed.contains(&holder))
                {
                    store::remove_controller_mapping(loro, mapping)?;
                }
                store::remove_node(loro, scene, &at)?;
                // A document of format 13 or older stores each beside the UiNode holding it.
                let older = (removed.iter().filter_map(|nested| nested.node())).filter(|nested| {
                    *nested != id
                        && (graph.nested_at(*nested)).is_some_and(|at| at.of_an_older_format)
                });
                for nested in older {
                    store::remove_node(
                        loro,
                        scene,
                        &StoredAt::root(HolderKind::Node, nested.into()),
                    )?;
                }
            }
            Edit::AddWire { wire, conversion } => {
                let scene = scene_of(wire.to.node, "wiring to")?;
                if scene_of(wire.from.node, "wiring from")? != scene {
                    return Err(internal_error!(
                        "wiring node {} to node {}, which are in different scenes",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                let stored_wires = &verify_graph(scene, "wiring in")?.stored_wires;
                if stored_wires.iter().any(|stored| stored.to == wire.to) {
                    return Err(internal_error!(
                        "wiring into an input of node {} that already holds a wire - the command must remove it first",
                        wire.to.node
                    ));
                }
                store::add_wire(loro, scene, wire)?;
                if let Some(conversion) = conversion {
                    store::set_wire_conversion(loro, scene, wire.to, Some(&conversion))?;
                }
            }
            Edit::RemoveWire(wire) => {
                let scene = scene_of(wire.to.node, "unwiring")?;
                if !verify_graph(scene, "unwiring in")?
                    .stored_wires
                    .contains(&wire)
                {
                    return Err(internal_error!(
                        "removing a wire from node {} to node {} that is not there",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                store::remove_wire(loro, scene, wire)?;
            }
            Edit::Rewire(wire) => {
                let scene = scene_of(wire.to.node, "rewiring to")?;
                if scene_of(wire.from.node, "rewiring from")? != scene {
                    return Err(internal_error!(
                        "rewiring node {} to node {}, which are in different scenes",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                let stored_wires = &verify_graph(scene, "rewiring in")?.stored_wires;
                if !stored_wires.iter().any(|stored| stored.to == wire.to) {
                    return Err(internal_error!(
                        "rewiring an input of node {} that holds no wire",
                        wire.to.node
                    ));
                }
                store::rewire(loro, scene, wire)?;
            }
            Edit::SetOwnedOutput { id, output } => {
                let nested = (document.nested_at(id))
                    .with_internal_context(|| format!("node {id} is nested in no input"))?;
                let (holder, input) = (nested.holder, nested.input.clone());
                let of_an_older_format = nested.of_an_older_format;
                let (scene, at) = document.stored_at(id)?;
                if of_an_older_format {
                    // A document of format 13 or older stores it on its wire into its holder.
                    let holder = (holder.node()).with_internal_context(|| {
                        format!("node {id}, of a document of format 13, is nested in a layer")
                    })?;
                    let into = InPin {
                        node: holder,
                        input: super::input_id(input.as_str()),
                    };
                    let wire = Wire {
                        from: OutPin { node: id, output },
                        to: into,
                    };
                    store::rewire(loro, scene, wire)?;
                } else {
                    store::set_owned_output(loro, scene, &at, output)?;
                }
            }
            Edit::SetWireConversion { to, conversion } => {
                let scene = scene_of(to.node, "setting the conversion of a wire into")?;
                let stored_wires =
                    &verify_graph(scene, "setting a wire's conversion in")?.stored_wires;
                if !stored_wires.iter().any(|stored| stored.to == to) {
                    return Err(internal_error!(
                        "setting the conversion of a wire into node {}, which holds none there",
                        to.node
                    ));
                }
                store::set_wire_conversion(loro, scene, to, conversion.as_ref())?;
            }
            Edit::MoveNode { id, to } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_pos(loro, scene, &at, to)?;
            }
            Edit::SetKind { id, kind } => {
                let (scene, at) = document.stored_at(id)?;
                document.verify_places_no_cycle(scene, kind.scene().as_slice())?;
                document.verify_may_hold(scene, &kind)?;
                for (input, default) in document.defaults_copied_onto(&kind, Some(id)) {
                    store::set_slot_value(loro, scene, &at, input, Some(&default))?;
                }
                store::set_kind(loro, scene, &at, &kind)?;
            }
            Edit::SetSlotValue { id, input, value } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_slot_value(loro, scene, &at, input, value.as_ref())?;
            }
            Edit::SetEnabled { id, enabled } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_enabled(loro, scene, &at, enabled)?;
            }
            Edit::SetFilter { id, filter } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_filter(loro, scene, &at, &filter)?;
            }
            Edit::SetResolutionScale { id, scale } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_resolution_scale(loro, scene, &at, scale)?;
            }
            Edit::SetBake { id, bake } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_bake(loro, scene, &at, bake)?;
            }
            Edit::SetValuesSetByOwner {
                id,
                values_set_by_owner,
            } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_values_set_by_owner(loro, scene, &at, &values_set_by_owner)?;
            }
            Edit::SetSplit { id, pin, split } => {
                let (scene, at) = document.stored_at(id)?;
                store::set_split(loro, scene, &at, &pin, split)?;
            }
            Edit::AddClip {
                id,
                scene,
                cell,
                kind,
            } => {
                verify_cell(scene, cell, "adding a clip to")?;
                if !matches!(kind, StoredKind::Placement(_)) {
                    return Err(internal_error!("adding clip {id}, which places no scene"));
                }
                add_placing(document, (scene, id), &kind, || {
                    store::insert_clip(loro, scene, id, cell, &kind)?;
                    Ok(StoredAt::root(HolderKind::Clip, id.into()))
                })?;
            }
            Edit::MoveClip { id, to } => {
                let (scene, at) = verify_clip(id, "moving")?;
                verify_cell(scene, to, "moving a clip to")?;
                store::set_clip_cell(loro, scene, &at, to)?;
            }
            Edit::SetClipWhileHidden { id, while_hidden } => {
                let (scene, at) = verify_clip(id, "setting what it does while hidden of")?;
                store::set_clip_while_hidden(loro, scene, &at, while_hidden)?;
            }
            Edit::AddLayer {
                scene,
                id,
                name,
                order,
            } => {
                verify_switcher(scene, "adding a layer to")?;
                if document.contains(id) {
                    return Err(internal_error!(
                        "adding layer {id}, which the document already holds"
                    ));
                }
                store::insert_layer(loro, scene, id, &name, order)?;
            }
            Edit::RemoveLayer(id) => {
                let (scene, at) = verify_layer(id, "removing")?;
                let switcher = verify_switcher(scene, "removing a layer from")?;
                let mut removed = document.nested_in(id);
                let clips: Vec<NodeId> = (switcher.clips.iter())
                    .filter(|(_, clip)| clip.cell.layer == id)
                    .map(|(clip, _)| *clip)
                    .collect();
                for clip in &clips {
                    removed.extend(document.nested_in(*clip));
                }
                document.remove_mappings_onto(&removed)?;
                for clip in clips {
                    store::remove_node(
                        loro,
                        scene,
                        &StoredAt::root(HolderKind::Clip, clip.into()),
                    )?;
                }
                store::remove_node(loro, scene, &at)?;
            }
            Edit::SetLayerOrder { id, order } => {
                let (scene, at) = verify_layer(id, "moving")?;
                store::set_layer_order(loro, scene, &at, order)?;
            }
            Edit::RenameLayer { id, name } => {
                let (scene, at) = verify_layer(id, "renaming")?;
                store::set_layer_name(loro, scene, &at, &name)?;
            }
            Edit::AddGridColumn {
                scene,
                id,
                name,
                order,
            } => {
                let switcher = verify_switcher(scene, "adding a column to")?;
                if switcher.settings.column_index(id).is_some() {
                    return Err(internal_error!(
                        "adding column {id} to scene {scene}, which already has it"
                    ));
                }
                store::insert_grid_column(loro, scene, id, name.as_deref(), order)?;
            }
            Edit::RemoveGridColumn { scene, id } => {
                let switcher = verify_column(scene, id, "removing a column of")?;
                if let Some((clip, _)) =
                    (switcher.clips.iter()).find(|(_, clip)| clip.cell.column == id)
                {
                    return Err(internal_error!(
                        "removing column {id} of scene {scene}, which holds clip {clip}"
                    ));
                }
                store::remove_grid_column(loro, scene, id)?;
            }
            Edit::SetGridColumnOrder { scene, id, order } => {
                verify_column(scene, id, "moving a column of")?;
                store::set_grid_column_order(loro, scene, id, order)?;
            }
            Edit::RenameGridColumn { scene, id, name } => {
                verify_column(scene, id, "renaming a column of")?;
                store::set_grid_column_name(loro, scene, id, name.as_deref())?;
            }
            Edit::SetDefaultWhileHidden {
                scene,
                while_hidden,
            } => {
                verify_switcher(scene, "setting what the clips do while hidden of")?;
                store::set_default_while_hidden(loro, scene, while_hidden)?;
            }
            Edit::AddControllerMapping { id, mapping } => {
                if document.controller_mapping(id).is_some() {
                    return Err(internal_error!(
                        "adding controller mapping {id}, which is already there"
                    ));
                }
                store::insert_controller_mapping(loro, id, &mapping)?;
            }
            Edit::SetControllerMapping { id, mapping } => {
                if document.controller_mapping(id).is_none() {
                    return Err(internal_error!(
                        "editing controller mapping {id}, which is not there"
                    ));
                }
                store::set_controller_mapping(loro, id, &mapping)?;
            }
            Edit::RemoveControllerMapping(id) => {
                if document.controller_mapping(id).is_none() {
                    return Err(internal_error!(
                        "removing controller mapping {id}, which is not there"
                    ));
                }
                store::remove_controller_mapping(loro, id)?;
            }
            Edit::SetControlReading { control, reading } => {
                store::set_control_reading(loro, &control, reading)?;
            }
            Edit::SetPlaybackSpeed(speed) => store::set_playback_speed(loro, speed)?,
            Edit::SetAudioSource(source) => {
                if let Some(asset) = source.asset()
                    && !document.assets.contains_key(&asset)
                {
                    return Err(internal_error!("hearing asset {asset}, which is not there"));
                }
                store::set_audio_source(loro, &source)?;
            }
        }
        document.commit_edit()
    }
}

/// Adds the placement `id`, of `kind`, to `scene`, as `insert` writes it, returning where; its
/// scene's defaults copied onto it (`Document::defaults_copied_onto`). A user error when it places,
/// directly or through others, `scene`.
fn add_placing(
    document: &Document,
    (scene, id): (SceneId, NodeId),
    kind: &StoredKind,
    insert: impl FnOnce() -> Result<StoredAt>,
) -> Result<()> {
    if document.contains(id) {
        return Err(internal_error!(
            "adding {id}, which the document already holds"
        ));
    }
    document.verify_places_no_cycle(scene, kind.scene().as_slice())?;
    document.verify_may_hold(scene, kind)?;
    let at = insert()?;
    for (input, default) in document.defaults_copied_onto(kind, None) {
        store::set_slot_value(&document.loro, scene, &at, input, Some(&default))?;
    }
    Ok(())
}

fn has_column(table: &AuthoredTable, id: ColumnId) -> bool {
    table.columns.iter().any(|column| column.id == id)
}

fn has_row(table: &AuthoredTable, id: RowId) -> bool {
    table.rows.iter().any(|row| row.id == id)
}

fn missing_column(table: &TableAt, column: ColumnId) -> utils::Error {
    internal_error!("{table} has no column {column}")
}

fn missing_row(table: &TableAt, row: RowId) -> utils::Error {
    internal_error!("{table} has no row {row}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::History;
    use crate::document::new_scene_id;
    use crate::document::test_support::*;
    use crate::document::{AssetFile, AuthoredIdMinter, ValueAddress, input_id, output_id};
    use crate::mappable_value::ValueSources;
    use crate::project::PreviewView;
    use coollab_formats::{AudioBands, BandId, InlineScene, NewBand};
    use slots::prelude::NumberValue;
    use slots::{SlotId, SlotPath};
    use std::collections::{BTreeMap, BTreeSet};

    /// What the round-trip tests compare: the wires, where every UiNode is, what it is and the
    /// values set on its inputs, and the output each placement nested in an input feeds it from.
    type Shape = (
        BTreeSet<Wire<NodeId>>,
        Vec<(NodeId, Pos2, String, BTreeMap<InputId, Value>)>,
        BTreeMap<NodeId, SlotId>,
    );

    fn shape(document: &Document) -> Shape {
        (
            document.graph().wires().iter().copied().collect(),
            (document.authored_scenes())
                .flat_map(|(_, _, source)| source.nodes())
                .map(|(id, node)| {
                    let what = node.payload.name(document.entries());
                    (id, node.pos, what, node.payload.node.slot_values().clone())
                })
                .collect(),
            (document.authored_scenes())
                .flat_map(|(_, _, source)| {
                    (source.nested.iter()).filter_map(|(id, at)| {
                        let holder = source.nested_in_inputs_of(at.holder.node()?)?;
                        Some((*id, holder.get(&at.input)?.output.clone()))
                    })
                })
                .collect(),
        )
    }

    /// Undoing then redoing lands exactly where the edit did, twice round,
    /// for every primitive.
    #[test]
    fn every_edit_is_undone_and_redone_exactly() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        let holder = place(&mut document, &mut minter, "post.fs");
        let nested = minter.mint();
        Edit::AddOwned {
            id: nested,
            owner: holder.into(),
            input: SlotId::new("input_image").unwrap(),
            output: output_id("main"),
            kind: scene_kind(&mut document, "generator.fs"),
            values_set_by_owner: BTreeMap::new(),
        }
        .apply(&mut document)
        .unwrap();
        let mut history = History::new(&document);
        let c = minter.mint();
        let scene = scene(&mut document);
        let edits = [
            Edit::AddNode {
                id: c,
                scene,
                kind: scene_kind(&mut document, "generator.fs"),
                pos: Pos2::new(50.0, 60.0),
            },
            Edit::AddWire {
                wire: wire(a, b, "input_image"),
                conversion: None,
            },
            Edit::MoveNode {
                id: a,
                to: Pos2::new(1.0, 2.0),
            },
            Edit::SetKind {
                id: a,
                kind: scene_kind(&mut document, "post.fs"),
            },
            // From the default to a value, then from one value to another.
            Edit::SetSlotValue {
                id: b.into(),
                input: input_id("amount"),
                value: Some(Value::Number(NumberValue(0.25))),
            },
            Edit::SetSlotValue {
                id: b.into(),
                input: input_id("amount"),
                value: Some(Value::Number(NumberValue(0.75))),
            },
            // And back to the default.
            Edit::SetSlotValue {
                id: b.into(),
                input: input_id("amount"),
                value: None,
            },
            Edit::RemoveWire(wire(a, b, "input_image")),
            Edit::RemoveNode(c),
            Edit::SetOwnedOutput {
                id: nested,
                output: output_id("another"),
            },
        ];
        for edit in edits {
            let before = shape(&document);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&mut document).unwrap();
            let after = shape(&document);
            assert_ne!(before, after, "{edit:?} changed nothing");
            for _ in 0..2 {
                history.undo(&mut document).unwrap();
                assert_eq!(shape(&document), before, "undoing {edit:?}");
                history.redo(&mut document).unwrap();
                assert_eq!(shape(&document), after, "redoing {edit:?}");
            }
        }
    }

    #[test]
    fn a_removed_node_comes_back_with_its_payload_and_position() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new(&document);
        let id = minter.mint();
        Edit::AddNode {
            id,
            scene: scene(&mut document),
            kind: scene_kind(&mut document, "post.fs"),
            pos: Pos2::new(7.0, 8.0),
        }
        .apply(&mut document)
        .unwrap();

        history.begin_entry(&mut document, None, 0.0).unwrap();
        Edit::RemoveNode(id).apply(&mut document).unwrap();
        history.commit_entry(&mut document).unwrap();
        assert!(!document.graph().contains(id));
        history.undo(&mut document).unwrap();

        let node = document.node(id).unwrap();
        assert_eq!(node.pos, Pos2::new(7.0, 8.0));
        assert_eq!(node.payload.name(document.entries()), "post");
    }

    /// The wires go with the UiNode: an edit leaves no wire to a UiNode that is
    /// gone, hidden ones included.
    #[test]
    fn removing_a_node_removes_its_wires() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(a, b, "input_image"));

        Edit::RemoveNode(a).apply(&mut document).unwrap();
        let scene = document.scene(document.scene_of(b).unwrap()).unwrap();
        let scene = scene.graph_source().unwrap();
        assert!(scene.graph().wires().is_empty());
        assert!(scene.stored_wires.is_empty());
    }

    fn mapping_onto(node: NodeId, slot: &str) -> ControllerMapping {
        let control = control::Control {
            device: control::DeviceName("Test".into()),
            channel: 0,
            kind: control::ControlKind::ControlChange(14),
        };
        let mapping = control::Mapping::learned(
            control,
            &control::MappableValue {
                value_type: slots::ValueType::Number,
                editing: slots::EditingSpec::of_soft_range(0.0, 1.0),
                display_range: slots::SoftRange::default(),
                current: Value::Number(NumberValue(0.5)),
            },
        )
        .unwrap();
        ControllerMapping {
            target: ValueAddress::Input {
                holder: node.into(),
                slot: SlotId::new(slot).unwrap(),
            },
            mapping,
        }
    }

    /// What a mapping onto `document` is checked against, its preview as a new project's.
    fn sources(document: &Document) -> ValueSources<'_> {
        ValueSources {
            document,
            preview: PreviewView::default(),
        }
    }

    /// A mapping lives as long as its UiNode, and one undo brings both back.
    #[test]
    fn removing_a_node_removes_its_mappings_and_undo_restores_them() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        let other = place(&mut document, &mut minter, "float_then_image.fs");
        let mut history = History::new(&document);
        let id = MappingId::from_raw(1);
        let kept = MappingId::from_raw(2);
        for (id, node) in [(id, post), (kept, other)] {
            Edit::AddControllerMapping {
                id,
                mapping: mapping_onto(node, "amount"),
            }
            .apply(&mut document)
            .unwrap();
        }

        history.begin_entry(&mut document, None, 0.0).unwrap();
        Edit::RemoveNode(post).apply(&mut document).unwrap();
        history.commit_entry(&mut document).unwrap();
        assert!(document.controller_mapping(id).is_none());
        assert!(document.controller_mapping(kept).is_some());

        history.undo(&mut document).unwrap();
        assert_eq!(
            document.controller_mapping(id),
            Some(&mapping_onto(post, "amount"))
        );
    }

    /// Wired, gone or of another type, a mapping is kept and says why it drives
    /// nothing.
    #[test]
    fn a_mapping_onto_a_wired_or_missing_input_is_broken() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        assert!((mapping_onto(post, "amount").verified_value(sources(&document))).is_ok());
        assert!((mapping_onto(post, "missing_input").verified_value(sources(&document))).is_err());
        add_wire(&mut document, wire(generator, post, "amount"));
        assert!((mapping_onto(post, "amount").verified_value(sources(&document))).is_err());
    }

    /// The preconditions a command owes the edit layer, reported as bugs.
    #[test]
    fn breaking_a_precondition_is_an_internal_error_not_a_fixup() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "generator.fs");
        let c = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(a, c, "input_image"));

        let occupied = Edit::AddWire {
            wire: wire(b, c, "input_image"),
            conversion: None,
        }
        .apply(&mut document);
        assert_eq!(occupied.unwrap_err().kind(), utils::ErrorKind::Internal);
        assert_eq!(document.graph().wires().len(), 1, "nothing was fixed up");

        let other_scene = new_scene_id().unwrap();
        Edit::AddScene {
            id: other_scene,
            name: "Other".to_owned(),
            spec: AuthoredSceneSpec::Graph,
            metadata: EntryMetadata::default(),
        }
        .apply(&mut document)
        .unwrap();
        let d = minter.mint();
        Edit::AddNode {
            id: d,
            scene: other_scene,
            kind: scene_kind(&mut document, "post.fs"),
            pos: Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let across = Edit::AddWire {
            wire: wire(a, d, "input_image"),
            conversion: None,
        }
        .apply(&mut document);
        assert_eq!(across.unwrap_err().kind(), utils::ErrorKind::Internal);

        let missing = Edit::MoveNode {
            id: minter.mint(),
            to: Pos2::ZERO,
        }
        .apply(&mut document);
        assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::Internal);
    }

    /// An asset comes and goes with undo like a scene does.
    #[test]
    fn asset_edits_are_undone_and_redone() {
        let mut document = Document::new();
        let mut history = History::new(&document);
        let id = AssetId::new().unwrap();
        let asset = Asset {
            file: AssetFile::Stored {
                extension: "png".to_owned(),
            },
            copy_from: None,
            content_hash: None,
            revision: 0,
            refreshed_by: None,
        };
        let updated = Asset {
            revision: 1,
            ..asset.clone()
        };
        for edit in [
            Edit::AddAsset { id, asset },
            Edit::UpdateAsset { id, asset: updated },
            Edit::RemoveAsset(id),
        ] {
            let before = document.asset(id).cloned();
            history.begin_entry(&mut document, None, 0.0).unwrap();
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&mut document).unwrap();
            let after = document.asset(id).cloned();
            assert_ne!(before, after, "{edit:?} changed nothing");
            history.undo(&mut document).unwrap();
            assert_eq!(document.asset(id).cloned(), before, "undoing {edit:?}");
            history.redo(&mut document).unwrap();
            assert_eq!(document.asset(id).cloned(), after, "redoing {edit:?}");
        }
    }

    /// A folder is set and taken away, and undo puts back the one before.
    #[test]
    fn a_folder_is_set_and_undone() {
        let mut document = Document::new();
        let scene = scene(&mut document);
        let mut history = History::new(&document);
        for set in [Some("Clips/Day 1".to_owned()), None] {
            let folder_of =
                |document: &Document| document.scene(scene).unwrap().folder().map(str::to_owned);
            let before = folder_of(&document);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            Edit::SetFolder {
                scene,
                folder: set.clone(),
            }
            .apply(&mut document)
            .unwrap();
            history.commit_entry(&mut document).unwrap();
            assert_eq!(folder_of(&document), set);
            history.undo(&mut document).unwrap();
            assert_eq!(folder_of(&document), before);
            history.redo(&mut document).unwrap();
        }
    }

    fn number_column(id: u64, name: &str, creation_rank: u64) -> Column {
        Column {
            id: ColumnId::from_raw(id),
            name: name.to_owned(),
            value_type: slots::ValueType::Number,
            alpha: None,
            role: None,
            creation_rank,
        }
    }

    const X: ColumnId = ColumnId::from_raw(1);
    const FIRST_ROW: RowId = RowId::from_raw(1);

    /// A table of one column `x` and one row, its cell `1`.
    fn table_document() -> (Document, SceneId) {
        let mut document = Document::new();
        let id = new_scene_id().unwrap();
        Edit::AddTable {
            id,
            name: "Table".to_owned(),
            origin: None,
            metadata: EntryMetadata::default(),
            table: AuthoredTable {
                columns: vec![number_column(1, "x", 0)],
                rows: vec![Row {
                    id: FIRST_ROW,
                    cells: [(X, "1".to_owned())].into(),
                }],
            },
        }
        .apply(&mut document)
        .unwrap();
        (document, id)
    }

    fn table(document: &Document, scene: SceneId) -> AuthoredTable {
        document.scene(scene).unwrap().table().unwrap().clone()
    }

    fn slot_ids(document: &Document, scene: SceneId) -> Vec<String> {
        let ids = table(document, scene).slot_ids();
        ids.iter().map(ToString::to_string).collect()
    }

    /// Only a table read from a CSV becomes an authored one: a built-in
    /// scene, though a copy, has no rows to author.
    #[test]
    fn only_a_csv_table_is_made_an_authored_table() {
        let mut document = Document::new();
        let id = new_scene_id().unwrap();
        Edit::AddCopy {
            id,
            scene: PortableScene {
                name: "Sort".to_owned(),
                origin: None,
                metadata: EntryMetadata::default(),
                dependencies: Dependencies::default(),
                source: CopySource::Scene(SceneCopySource::BuiltIn(
                    coollab_formats::BuiltInSource {
                        id: "table.sort".to_owned(),
                    },
                )),
            },
        }
        .apply(&mut document)
        .unwrap();
        let made = Edit::MakeTable {
            id,
            table: AuthoredTable {
                columns: vec![number_column(1, "x", 0)],
                rows: Vec::new(),
            },
        }
        .apply(&mut document);
        assert_eq!(made.unwrap_err().kind(), utils::ErrorKind::Internal);
    }

    /// Undoing then redoing lands exactly where the edit did, for every
    /// edit of a table.
    #[test]
    fn every_table_edit_is_undone_and_redone_exactly() {
        let (mut document, scene) = table_document();
        let mut history = History::new(&document);
        let y = number_column(2, "y", 1);
        let second_row = RowId::from_raw(2);
        let edits = [
            Edit::AddColumn {
                scene,
                column: y.clone(),
                at: 0,
            },
            Edit::SetColumn {
                scene,
                column: Column {
                    name: "height".to_owned(),
                    value_type: slots::ValueType::Text,
                    ..y.clone()
                },
            },
            Edit::AddRow {
                table: TableAt::Scene(scene),
                row: Row {
                    id: second_row,
                    cells: BTreeMap::new(),
                },
                index: 1,
            },
            Edit::SetCell {
                table: TableAt::Scene(scene),
                row: second_row,
                column: y.id,
                text: Some("tall".to_owned()),
            },
            Edit::SetCell {
                table: TableAt::Scene(scene),
                row: second_row,
                column: y.id,
                text: None,
            },
            Edit::RemoveRow {
                table: TableAt::Scene(scene),
                row: FIRST_ROW,
            },
            Edit::RemoveColumn { scene, column: X },
        ];
        for edit in edits {
            let before = table(&document, scene);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&mut document).unwrap();
            let after = table(&document, scene);
            assert_ne!(before, after, "{edit:?} changed nothing");
            for _ in 0..2 {
                history.undo(&mut document).unwrap();
                assert_eq!(table(&document, scene), before, "undoing {edit:?}");
                history.redo(&mut document).unwrap();
                assert_eq!(table(&document, scene), after, "redoing {edit:?}");
            }
        }
    }

    /// Two people each adding a keyword to a scene at once, one of them also
    /// writing its description: both keywords and the description are kept.
    #[test]
    fn two_peers_adding_a_keyword_at_once_both_keep_theirs() {
        let mut first = Document::new();
        let scene = scene(&mut first);
        let mut second = Document::new();
        second.import(&[first.export()]).unwrap();
        for (document, keyword, description) in [
            (&mut first, "glow", Some("Shines")),
            (&mut second, "shine", None),
        ] {
            Edit::SetMetadata {
                scene,
                metadata: EntryMetadata {
                    keywords: BTreeSet::from([keyword.to_owned()]),
                    description: description.map(str::to_owned),
                    ..EntryMetadata::default()
                },
            }
            .apply(document)
            .unwrap();
        }
        let (from_first, from_second) = (first.export(), second.export());
        first.import(&[from_second]).unwrap();
        second.import(&[from_first]).unwrap();

        let metadata = first.scene(scene).unwrap().metadata().clone();
        assert_eq!(metadata, *second.scene(scene).unwrap().metadata());
        assert!(metadata.keywords.iter().eq(["glow", "shine"]));
        assert_eq!(metadata.description.as_deref(), Some("Shines"));
    }

    /// Two people adding a column of one name at once: both columns are
    /// kept, told apart the same way on both sides, never renamed.
    #[test]
    fn two_peers_adding_a_column_at_once_both_keep_theirs() {
        let (mut first, scene) = table_document();
        let mut second = Document::new();
        second.import(&[first.export()]).unwrap();
        for (document, id) in [(&mut first, 2), (&mut second, 3)] {
            let created = table(document, scene).next_creation_rank();
            Edit::AddColumn {
                scene,
                column: number_column(id, "size", created),
                at: 1,
            }
            .apply(document)
            .unwrap();
        }
        let (from_first, from_second) = (first.export(), second.export());
        first.import(&[from_second]).unwrap();
        second.import(&[from_first]).unwrap();

        assert_eq!(table(&first, scene), table(&second, scene));
        let mut ids = slot_ids(&first, scene);
        ids.sort();
        assert_eq!(ids, ["size", "size_2", "x"]);
        let names: Vec<String> = table(&first, scene)
            .columns
            .into_iter()
            .map(|column| column.name)
            .collect();
        assert_eq!(names.iter().filter(|name| *name == "size").count(), 2);
    }

    /// One person choosing a wire's conversion while another wires a new
    /// source into its input: both keep theirs.
    #[test]
    fn two_peers_changing_a_wire_s_conversion_and_its_source_both_keep_theirs() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut first = Document::new();
        let a = place(&mut first, &mut minter, "generator.fs");
        let b = place(&mut first, &mut minter, "generator.fs");
        let post = place(&mut first, &mut minter, "post.fs");
        add_wire(&mut first, wire(a, post, "input_image"));
        let mut second = Document::new();
        second.import(&[first.export()]).unwrap();

        let floor = Conversion {
            read_in: Some(slots::ReadIn::Rounded(slots::Rounding::Floor)),
            ..Conversion::default()
        };
        let to = input(post, "input_image");
        Edit::SetWireConversion {
            to,
            conversion: Some(floor.clone()),
        }
        .apply(&mut first)
        .unwrap();
        Edit::Rewire(wire(b, post, "input_image"))
            .apply(&mut second)
            .unwrap();
        let (from_first, from_second) = (first.export(), second.export());
        first.import(&[from_second]).unwrap();
        second.import(&[from_first]).unwrap();

        for document in [&first, &second] {
            assert_eq!(
                document.graph().wires(),
                &[wire(b, post, "input_image")],
                "the new source holds"
            );
            assert_eq!(
                document.wire_conversion(to),
                Some(&floor),
                "the choice holds"
            );
        }
    }

    /// One person setting a value on a step of a wire's bridge while another chooses the wire's
    /// conversion: both keep theirs, the step held in the wire's map.
    #[test]
    fn two_peers_editing_a_wire_s_bridge_and_its_conversion_both_keep_theirs() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut first = Document::new();
        let a = place(&mut first, &mut minter, "generator.fs");
        let post = place(&mut first, &mut minter, "post.fs");
        add_wire(&mut first, wire(a, post, "input_image"));
        let to = input(post, "input_image");
        let step: NodeId = minter.mint();
        let scene = first.scene_of(post).unwrap();
        Edit::AddHeld {
            id: step,
            scene,
            held_by: HeldBy::BridgeStep { wire: to, hop: 0 },
            kind: scene_kind(&mut first, "post.fs"),
        }
        .apply(&mut first)
        .unwrap();
        let mut second = Document::new();
        second.import(&[first.export()]).unwrap();

        let value = Value::Number(NumberValue(2.0));
        let set_on = input_id("amount");
        Edit::SetSlotValue {
            id: step.into(),
            input: set_on,
            value: Some(value.clone()),
        }
        .apply(&mut first)
        .unwrap();
        let floor = Conversion {
            read_in: Some(slots::ReadIn::Rounded(slots::Rounding::Floor)),
            ..Conversion::default()
        };
        Edit::SetWireConversion {
            to,
            conversion: Some(floor.clone()),
        }
        .apply(&mut second)
        .unwrap();
        let (from_first, from_second) = (first.export(), second.export());
        first.import(&[from_second]).unwrap();
        second.import(&[from_first]).unwrap();

        for document in [&first, &second] {
            assert_eq!(document.bridge_steps(to), [step]);
            let values = document.input_values(step).unwrap();
            assert_eq!(values.slot_value(set_on), Some(&value));
            assert_eq!(document.wire_conversion(to), Some(&floor));
        }
    }

    /// Two people writing two cells of one row both keep theirs.
    #[test]
    fn two_peers_writing_two_cells_of_a_row_both_keep_theirs() {
        let (mut first, scene) = table_document();
        let y = number_column(2, "y", 1);
        Edit::AddColumn {
            scene,
            column: y.clone(),
            at: 1,
        }
        .apply(&mut first)
        .unwrap();
        let mut second = Document::new();
        second.import(&[first.export()]).unwrap();
        for (document, column, text) in [(&mut first, X, "5"), (&mut second, y.id, "7")] {
            Edit::SetCell {
                table: TableAt::Scene(scene),
                row: FIRST_ROW,
                column,
                text: Some(text.to_owned()),
            }
            .apply(document)
            .unwrap();
        }
        first.import(&[second.export()]).unwrap();
        let cells = table(&first, scene).cells().unwrap();
        assert_eq!(cells.columns[&X].texts, ["5"]);
        assert_eq!(cells.columns[&y.id].texts, ["7"]);
    }

    /// Four people editing the bands of one Audio Levels at once - renaming the Bass, moving the
    /// Mids first, adding a band and renaming the Mids, removing the Highs - all keep theirs, the
    /// same on every side. The Mids renamed by one while another moves them proves a move is a
    /// move, not a delete and an insert, which would lose the rename.
    #[test]
    fn peers_renaming_moving_adding_and_removing_bands_at_once_all_keep_theirs() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut first = Document::new();
        let scene = scene(&mut first);
        let levels = minter.mint();
        Edit::AddNode {
            id: levels,
            scene,
            kind: StoredKind::audio_levels(AudioBands::default()),
            pos: Pos2::ZERO,
        }
        .apply(&mut first)
        .unwrap();
        let mut peers: Vec<Document> = (0..3)
            .map(|_| {
                let mut peer = Document::new();
                peer.import(&[first.export()]).unwrap();
                peer
            })
            .collect();
        peers.insert(0, first);

        let [bass, mids, highs, kick] = [1, 2, 3, 99].map(BandId::from_raw);
        let edits: [&BandsEdit<'_>; 4] = [
            &|bands| bands.with_band_renamed(bass, "Low end"),
            &|bands| bands.with_band_moved(mids, 0),
            &|bands| {
                let kick_band = NewBand {
                    name: Some("Kick".to_owned()),
                    ..NewBand::default()
                };
                (bands.with_band_added(kick, kick_band))
                    .and_then(|bands| bands.with_band_renamed(mids, "Middle"))
            },
            &|bands| bands.with_band_removed(highs),
        ];
        for (peer, edit) in peers.iter_mut().zip(edits) {
            let bands = edit(&bands_of(peer, levels)).unwrap();
            Edit::SetKind {
                id: levels,
                kind: StoredKind::audio_levels(bands),
            }
            .apply(peer)
            .unwrap();
        }
        let updates: Vec<Vec<u8>> = peers.iter().map(Document::export).collect();
        for peer in &mut peers {
            peer.import(&updates).unwrap();
        }

        for peer in &peers {
            let names: Vec<String> = (bands_of(peer, levels).bands().iter())
                .map(|band| band.name.clone())
                .collect();
            assert_eq!(names, ["Middle", "Volume", "Low end", "Kick"]);
        }
    }

    /// Each edit of an Audio Levels' bands is undone and redone exactly.
    #[test]
    fn every_edit_of_the_bands_is_undone_and_redone_exactly() {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let scene = scene(&mut document);
        let levels = minter.mint();
        Edit::AddNode {
            id: levels,
            scene,
            kind: StoredKind::audio_levels(AudioBands::default()),
            pos: Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let mut history = History::new(&document);
        let [volume, bass, kick] = [0, 1, 99].map(BandId::from_raw);
        let edits: [&BandsEdit<'_>; 4] = [
            &|bands| bands.with_band_added(kick, NewBand::default()),
            &|bands| bands.with_band_moved(volume, 4),
            &|bands| bands.with_band_renamed(bass, "Low end"),
            &|bands| bands.with_band_removed(bass),
        ];
        for edit in edits {
            let before = bands_of(&document, levels);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            Edit::SetKind {
                id: levels,
                kind: StoredKind::audio_levels(edit(&before).unwrap()),
            }
            .apply(&mut document)
            .unwrap();
            history.commit_entry(&mut document).unwrap();
            let after = bands_of(&document, levels);
            assert_ne!(before, after);
            for _ in 0..2 {
                history.undo(&mut document).unwrap();
                assert_eq!(bands_of(&document, levels), before);
                history.redo(&mut document).unwrap();
                assert_eq!(bands_of(&document, levels), after);
            }
        }
    }

    /// An edit of an Audio Levels' bands, as a command makes it.
    type BandsEdit<'a> = dyn Fn(&AudioBands) -> Result<AudioBands> + 'a;

    fn bands_of(document: &Document, node: NodeId) -> AudioBands {
        let payload = &document.node(node).unwrap().payload;
        let Some(InlineScene::AudioLevels(bands)) = payload.node.kind().inline() else {
            panic!("node {node} is no Audio Levels node");
        };
        bands.clone()
    }

    /// A removed column's cells stay in the rows, ignored, and come back
    /// with it on undo.
    #[test]
    fn a_removed_columns_cells_are_ignored_and_come_back_with_an_undo() {
        let (mut document, scene) = table_document();
        let mut history = History::new(&document);
        history.begin_entry(&mut document, None, 0.0).unwrap();
        Edit::RemoveColumn { scene, column: X }
            .apply(&mut document)
            .unwrap();
        history.commit_entry(&mut document).unwrap();
        let cells = table(&document, scene).cells().unwrap();
        assert!(cells.columns.is_empty());
        assert_eq!(cells.row_count, 1);

        history.undo(&mut document).unwrap();
        assert_eq!(
            table(&document, scene).cells().unwrap().columns[&X].texts,
            ["1"]
        );
    }

    /// The interface is the columns': a cell edit leaves the scene's
    /// compile as it was, a column edit does not.
    #[test]
    fn a_cell_edit_changes_what_is_read_and_not_what_compiles() {
        let (mut document, scene) = table_document();
        let key = |document: &Document| {
            document
                .compilable_scenes()
                .get(scene)
                .unwrap()
                .compile_hash()
        };
        let before = key(&document);
        let changed_at = document.table_changed_at(&TableAt::Scene(scene));
        Edit::SetCell {
            table: TableAt::Scene(scene),
            row: FIRST_ROW,
            column: X,
            text: Some("2".to_owned()),
        }
        .apply(&mut document)
        .unwrap();
        assert_eq!(key(&document), before);
        assert_ne!(
            document.table_changed_at(&TableAt::Scene(scene)),
            changed_at
        );

        Edit::SetColumn {
            scene,
            column: number_column(1, "width", 0),
        }
        .apply(&mut document)
        .unwrap();
        assert_ne!(key(&document), before);
    }

    /// The value set on the input `slot` of a new UiNode of the kind `kind` gives - by a peer, by
    /// hand - as it is read, and whether it was outside the input's domain.
    fn read_value_set_on(
        kind: impl FnOnce(&mut Document) -> StoredKind,
        slot: &str,
        value: Value,
    ) -> (Value, bool) {
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let id = minter.mint();
        let scene = scene(&mut document);
        let kind = kind(&mut document);
        Edit::AddNode {
            id,
            scene,
            kind,
            pos: Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        Edit::SetSlotValue {
            id: id.into(),
            input: input_id(slot),
            value: Some(value),
        }
        .apply(&mut document)
        .unwrap();
        let slot = SlotPath::of_slot(SlotId::new(slot).unwrap());
        let (read, outside) = (document.node(id).unwrap().payload)
            .input_values()
            .unwired_value(&slot)
            .unwrap();
        (read.into_owned(), outside.is_some())
    }

    /// A value outside its input's domain - set by a peer, by hand, or before a scene update
    /// narrowed the domain - is read brought into it, and says so: the Rings' count is never
    /// negative.
    #[test]
    fn a_value_set_outside_its_pin_s_domain_is_read_inside_it_with_a_warning() {
        use slots::prelude::IntegerValue;
        assert_eq!(
            read_value_set_on(
                |document| scene_kind(document, "Bricks/Rings.clbbrick"),
                "count",
                Value::Integer(IntegerValue(-2))
            ),
            (Value::Integer(IntegerValue(0)), true)
        );
    }

    /// A percentage of a range set past its range is read as it is, with no warning: 3 is 300% of
    /// its range, which no domain bounds.
    #[test]
    fn a_percentage_set_past_its_range_is_read_as_it_is() {
        use slots::prelude::PercentageValue;
        let percentage = |_: &mut Document| {
            (coollab_formats::intrinsic_ui_node_entries().iter())
                .find(|intrinsic| intrinsic.id == "value.percentage")
                .unwrap()
                .kind
                .clone()
        };
        assert_eq!(
            read_value_set_on(
                percentage,
                coollab_formats::VALUE_INPUT,
                Value::Percentage(PercentageValue(3.0))
            ),
            (Value::Percentage(PercentageValue(3.0)), false)
        );
    }
}
