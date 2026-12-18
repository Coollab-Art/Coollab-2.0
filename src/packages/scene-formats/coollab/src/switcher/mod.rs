//! The Switcher scene: a grid of scene placements, each row a layer showing one clip at a time,
//! the layers composited bottom to top. It has no input, and gives the composited `Color` image.
//!
//! Each layer is placed as one `HirSwitcher`, its clips by column, each clip a body placing its
//! placement with nothing arriving at its inputs, and its transition a body placing the layer's
//! transition, fed the outgoing and the incoming images and the progress. The layers are
//! composited through each one's blend, fed the layer's image over what the layers below make,
//! the bottom one over transparent. A layer holds its values (its selection, how long a
//! transition lasts) as a graph's Value UiNode does, under its [`LayerId`]; its transition and
//! its blend are nested in it, each under the input it feeds, as a pick is in its input.

#[cfg(test)]
mod tests;

use crate::ui_graph::{HostScene, SceneLowering, verify_reads_only_declared_roles};
use crate::ui_node_kind::value_encoding;
use crate::{AuthoredSceneKind, FedInput, NestedUiPlacement, Placement, output_feeding};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirSwitcher, baked_as_image_data, transition_duration_default};
use compiler::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyColorImage, DtyEnum, DtyNumber, WhileHidden};
use runtime::{EntryDeclaration, Key, UiNodePath, ValueKey};
use scene_format::{
    InterfaceState, SceneFormat, SceneId, ScenePlacementId, Scenes, Wire, unwired_image_data,
};
use slots::prelude::{EnumOption, EnumValue, Value};
use slots::{
    AcceptedEncodings, ArchetypePart, ByDimension, DefaultFunction, Dimension, EditingSpec,
    Encoding, EntryId, InputSlot, InputSlotContract, Interface, LeafInput, LeafType,
    LibraryEntryId, ProducedEncoding, ResolutionScale, SlotId, SlotPath, ValueType,
};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, sorted_by_order, user_error};

runtime::authored_id_type!(
    /// Identifies a layer of a Switcher scene across every edit: what the values it holds are keyed
    /// by in its scene's value store, and what the state of what it shows is kept under.
    LayerId
);

runtime::authored_id_type!(
    /// Identifies a column of a Switcher scene's grid across every edit: what a clip names its
    /// cell by, so adding, removing or moving a column moves no clip.
    GridColumnId
);

/// What a Switcher scene holds, as its document authors it.
#[derive(Debug, Clone, PartialEq)]
pub struct Switcher {
    /// The authored scene it is: what keys the values of its layers and of its placements.
    pub scene: SceneId,
    pub settings: SwitcherSettings,
    /// In any order: they stack by their `order`.
    pub layers: Vec<Layer>,
    /// In any order. Of two clips in one cell, which a merge of two sessions can make, the one of
    /// the smaller id shows ([`Switcher::clips_winning_their_cell`]).
    pub clips: Vec<Clip>,
}

/// A cell of a Switcher's grid: a layer, and a column of it, each by its id, so moving or adding
/// a column or a layer moves no clip.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct GridCell {
    pub layer: LayerId,
    pub column: GridColumnId,
}

/// A Switcher scene's settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SwitcherSettings {
    /// Its columns, in order: a clip and a layer's selection each name one by its id.
    pub columns: Vec<GridColumn>,
    /// What a clip setting none does while its layer shows another.
    pub while_hidden: WhileHidden,
}

/// A column of a Switcher scene's grid.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct GridColumn {
    pub id: GridColumnId,
    /// What the user named it; `None` shows its number.
    pub name: Option<String>,
}

impl SwitcherSettings {
    /// The place of the column `id` among its columns, from 0; `None` once it is removed, as a
    /// merge can leave a clip naming one.
    pub fn column_index(&self, id: GridColumnId) -> Option<usize> {
        self.columns.iter().position(|column| column.id == id)
    }

    /// What the column `id` is called: its name, else its place from 1; `None` once it is
    /// removed.
    pub fn column_label(&self, id: GridColumnId) -> Option<String> {
        let (index, column) = indexed(&self.columns).find(|(_, column)| column.id == id)?;
        Some(column_label(index, column))
    }

    /// What each of its columns is called ([`Self::column_label`]), left to right.
    pub fn column_labels(&self) -> Vec<String> {
        (indexed(&self.columns))
            .map(|(index, column)| column_label(index, column))
            .collect()
    }
}

/// What the column `column`, at `index` among its Switcher's, is called: its name, else its
/// place from 1.
fn column_label(index: i64, column: &GridColumn) -> String {
    (column.name.clone()).unwrap_or_else(|| (index + 1).to_string())
}

/// `columns`, each with its place among them, from 0.
fn indexed(columns: &[GridColumn]) -> impl Iterator<Item = (i64, &GridColumn)> {
    (0_i64..).zip(columns)
}

/// A row of a Switcher scene's grid: one clip shown at a time, switched through its transition,
/// composited over the layers below through its blend.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: LayerId,
    /// What the user named it.
    pub name: String,
    /// Where it stacks: the layers are composited by increasing order, the lowest at the bottom.
    pub order: f64,
    /// Its transition, under [`transition_input`] (none cuts), and its blend, under
    /// [`blend_input`]: what a pick is to its input, its default while none is picked
    /// ([`layer_function_inputs`]).
    pub nested: BTreeMap<SlotId, NestedUiPlacement>,
}

/// A clip: a placement in a cell of the grid, nothing arriving at its inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub cell: GridCell,
    pub placement: Placement,
    /// What it does while its layer shows another; `None` for its Switcher's default.
    pub while_hidden: Option<WhileHidden>,
}

/// The id of a Switcher scene's one output, its image (`Interface::image_generator`'s).
const SWITCHER_OUTPUT: &str = "image";

/// The id of a layer's input its transition is nested under.
pub const TRANSITION_INPUT: &str = "transition";
/// The id of a layer's input its blend is nested under.
pub const BLEND_INPUT: &str = "blend";
/// The id of a layer's value naming the column it shows.
pub const SELECTION_INPUT: &str = "selection";
/// The id of a layer's value saying how long a transition lasts.
pub const TRANSITION_DURATION_INPUT: &str = "transition_duration";

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub fn transition_input() -> SlotId {
    SlotId::new(TRANSITION_INPUT).unwrap()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub fn blend_input() -> SlotId {
    SlotId::new(BLEND_INPUT).unwrap()
}

#[expect(clippy::unwrap_used, reason = "a constant following the id convention")]
pub fn selection_input_id() -> SlotId {
    SlotId::new(SELECTION_INPUT).unwrap()
}

/// An input of a layer taking a scene of a group, nested in it: its transition, its blend.
pub struct LayerFunctionInput {
    pub id: SlotId,
    /// What is placed there while nothing is: Mix Colors, Normal.
    pub default: DefaultFunction,
    /// The part its output feeding the layer plays.
    pub output: ArchetypePart,
    /// The parts of its inputs the layer feeds, nothing placed into them: the images, the
    /// progress.
    pub passed: &'static [ArchetypePart],
}

/// A layer's transition and its blend, each with its default.
pub fn layer_function_inputs() -> [LayerFunctionInput; 2] {
    [
        LayerFunctionInput {
            id: transition_input(),
            default: DefaultFunction::of_entry(default_transition()),
            output: ArchetypePart::TransitionOutput,
            passed: &[
                ArchetypePart::TransitionFrom,
                ArchetypePart::TransitionTo,
                ArchetypePart::TransitionProgress,
            ],
        },
        LayerFunctionInput {
            id: blend_input(),
            default: DefaultFunction::of_entry(default_blend()),
            output: ArchetypePart::BlendOutput,
            passed: &[ArchetypePart::BlendOver, ArchetypePart::BlendUnder],
        },
    ]
}

/// The transition placed before one is picked: Mix Colors.
pub fn default_transition() -> LibraryEntryId {
    coollab_entry("Mix Colors")
}

/// The blend placed before one is picked: Normal, which declares Over's id, the one projects name
/// it by.
pub fn default_blend() -> LibraryEntryId {
    coollab_entry("Over")
}

fn coollab_entry(id: &str) -> LibraryEntryId {
    #[expect(clippy::unwrap_used, reason = "a valid constant id")]
    LibraryEntryId::coollab(EntryId::new(id).unwrap())
}

/// The values a layer holds, edited in its Inspector, each read from its scene's value store
/// under the layer's id: the column it shows, of a Switcher of `columns`, and how long a
/// transition lasts.
pub fn layer_inputs(columns: &[GridColumn]) -> Result<Vec<InputSlot>> {
    let selection = selection_slot(columns);
    let duration_type = LeafType::single(ValueType::Duration);
    let (default, editing_spec, domain) = transition_duration_default();
    let encodings = AcceptedEncodings::only(value_encoding(&duration_type)?);
    let duration = InputSlot::new(InputSlotContract::of_leaves(
        SlotId::new(TRANSITION_DURATION_INPUT)?,
        ByDimension::Same(LeafInput {
            domain: Some(domain),
            ..LeafInput::new(duration_type, encodings)
        }),
    ))
    .with_default(default, editing_spec)
    .with_label(Some("Transition duration".to_owned()), None);
    Ok(vec![selection, duration])
}

// The selection at the format's boundary: an Enum of `None` and the columns, each labelled by its
// id, so adding, removing or moving a column changes no layer's selection. `HirSwitcher` takes that
// Enum as it is, each of its columns selected by its option's label, `None` and a removed column's
// naming none. Only these functions know the selection's type and its labels.

/// A layer's selection, of a Switcher of `columns`: an Enum of [`selection_options`], starting
/// on `None`.
fn selection_slot(columns: &[GridColumn]) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        selection_input_id(),
        LeafType::single(ValueType::Enum),
        AcceptedEncodings::only(Encoding::Enum),
    ))
    .with_default(
        Value::Enum(EnumValue::from_option(&no_column())),
        EditingSpec::of_options(selection_options(columns)),
    )
    .with_label(Some("Selection".to_owned()), None)
}

/// The options of a layer's selection, of a Switcher of `columns`: `None`, then each column,
/// labelled by its id, shown by its name, else its number.
pub fn selection_options(columns: &[GridColumn]) -> Vec<EnumOption> {
    let columns = indexed(columns).map(|(index, column)| column_option(index, column));
    std::iter::once(no_column()).chain(columns).collect()
}

/// The value of a layer's selection, of a Switcher of `columns`, showing `column`, nothing for
/// `None`. A column it has not - removed meanwhile - is no option, and shows nothing, as it would
/// once removed.
pub fn selection_value(columns: &[GridColumn], column: Option<GridColumnId>) -> Value {
    let value = match column {
        None => EnumValue::from_option(&no_column()),
        Some(id) => match indexed(columns).find(|(_, column)| column.id == id) {
            Some((index, column)) => EnumValue::from_option(&column_option(index, column)),
            None => EnumValue::label_only(selected_by(id)),
        },
    };
    Value::Enum(value)
}

// An option's int is its place in the dropdown, which nothing reads: a selection is read by its
// label alone, as a Rust enum's is.

/// The option of a selection naming `column`, at `index` among its Switcher's columns.
fn column_option(index: i64, column: &GridColumn) -> EnumOption {
    EnumOption {
        as_int: index + 1,
        as_string: selected_by(column.id),
        shown_as: Some(column_label(index, column)),
    }
}

/// The option of a selection naming no column, which empties its layer.
fn no_column() -> EnumOption {
    EnumOption {
        as_int: 0,
        as_string: "None".to_owned(),
        shown_as: None,
    }
}

/// The label of the option selecting the column `id`.
fn selected_by(id: GridColumnId) -> String {
    id.to_string()
}

impl Switcher {
    /// What of it its compiled executable depends on, for one session: a change recompiles it.
    /// Not its columns' names, nor its layers' values, which its simulation reads.
    pub fn compile_hash(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        let Switcher {
            scene,
            settings,
            layers: _,
            clips: _,
        } = self;
        (scene, settings.while_hidden).hash(&mut hasher);
        // Its columns, which each of its switchers lists, each with the label selecting it.
        for column in &settings.columns {
            column.id.hash(&mut hasher);
        }
        for layer in self.stacked_layers() {
            let Layer {
                id,
                name,
                order: _,
                nested,
            } = layer;
            (id, name).hash(&mut hasher);
            for (input, nested) in nested {
                (input, &nested.chosen_output).hash(&mut hasher);
                nested.placement.hash_whole(&mut hasher);
            }
        }
        for clip in self.clips_winning_their_cell().into_values() {
            let Clip {
                cell,
                placement,
                while_hidden,
            } = clip;
            (cell, while_hidden).hash(&mut hasher);
            placement.hash_whole(&mut hasher);
        }
        hasher.finish()
    }

    /// Its layers, bottom first: by their order, then by their ids.
    fn stacked_layers(&self) -> Vec<&Layer> {
        sorted_by_order(&self.layers, |layer| (layer.order, layer.id))
    }

    /// The clip of each cell holding one: of two in one cell, which a merge of two sessions can
    /// make, the one of the smaller id, the other never shown. Orphaned clips included
    /// ([`Self::orphaned_clips`]).
    pub fn clips_winning_their_cell(&self) -> BTreeMap<GridCell, &Clip> {
        winning_clip_of_each_cell(
            (self.clips.iter()).map(|clip| (clip.cell, clip.placement.id, clip)),
        )
    }

    /// Whether `cell` is one of its cells: its layer and its column are there.
    pub fn has_cell(&self, cell: GridCell) -> bool {
        (self.layers.iter()).any(|layer| layer.id == cell.layer)
            && self.settings.column_index(cell.column).is_some()
    }

    /// The clips in no cell of it, their layer or their column removed by another session
    /// meanwhile, which a merge can leave: they show nowhere.
    pub fn orphaned_clips(&self) -> impl Iterator<Item = &Clip> {
        (self.clips.iter()).filter(|clip| !self.has_cell(clip.cell))
    }
}

/// Of `clips`, each with its cell and the id of its placement, the one each cell holding one
/// shows: of two in one cell, which a merge of two sessions can make, the one of the smaller id,
/// the other never shown. For a holder of clips other than a [`Switcher`], as an editor projects
/// one.
pub fn winning_clip_of_each_cell<T>(
    clips: impl IntoIterator<Item = (GridCell, ScenePlacementId, T)>,
) -> BTreeMap<GridCell, T> {
    let mut winning: BTreeMap<GridCell, (ScenePlacementId, T)> = BTreeMap::new();
    for (cell, id, clip) in clips {
        if winning.get(&cell).is_none_or(|(known, _)| id < *known) {
            winning.insert(cell, (id, clip));
        }
    }
    (winning.into_iter())
        .map(|(cell, (_, clip))| (cell, clip))
        .collect()
}

/// A Switcher scene, and the scenes its placements place, as they were when it was derived:
/// whoever derives it derives it again when one of those changes. Not a file: it lives in its
/// project's document.
#[derive(Debug, Clone)]
pub struct SwitcherScene {
    switcher: Switcher,
    scenes: Scenes,
    /// Read once: what its graph is built against; pending while a scene it places is.
    interface: InterfaceState,
}

impl SwitcherScene {
    pub fn new(switcher: Switcher, scenes: Scenes) -> Self {
        let mut scene = Self {
            switcher,
            scenes,
            interface: InterfaceState::Pending,
        };
        if !scene.scenes.any_pending() {
            scene.interface = scene.derive_interface().map(Arc::new).into();
        }
        scene
    }

    /// What its graph is built against ([`SceneFormat::interface`]), why it has none, or that a
    /// scene it places is still being worked out.
    pub fn interface_state(&self) -> &InterfaceState {
        &self.interface
    }

    /// Its interface: no input but the inherited roles what it places reads, read off its graph,
    /// and the composited image out.
    fn derive_interface(&self) -> Result<Interface> {
        let mut graph = HirGraph::new();
        self.lower(&mut graph)?;
        let mut roles: Vec<_> = graph.role_parameters().into_iter().cloned().collect();
        roles.sort_by_key(|role| role.slot_id());
        let mut interface =
            Interface::image_generator(LeafType::IMAGE, ProducedEncoding::AtRuntime)?;
        interface.inputs = roles
            .into_iter()
            .map(InputSlot::of_inherited_role)
            .collect();
        Ok(interface)
    }

    /// Its layers into `graph`, composited, its output: its warnings.
    fn lower(&self, graph: &mut HirGraph) -> Result<Vec<Error>> {
        let mut lowering = SceneLowering::held_in(self.host(), &self.scenes);
        let mut warnings = Vec::new();
        let mut composite = unwired_image_data(graph).into_output_pin();
        let winning = self.switcher.clips_winning_their_cell();
        for layer in self.switcher.stacked_layers() {
            let located = |error: Error| {
                (error.context(format!("the layer '{}'", layer.name)))
                    .attach(layer.id.as_authored())
            };
            let (layer_composite, layer_warnings) = self
                .lower_layer(graph, &mut lowering, (layer, &winning), composite)
                .map_err(located)?;
            composite = layer_composite;
            warnings.extend(layer_warnings.into_iter().map(located));
        }
        let image = shown_image_data(graph, composite)?;
        graph.add_output(SWITCHER_OUTPUT, image);
        Ok(warnings)
    }

    /// The scene its placements are placed in: what keys the values of their inputs left
    /// unwired.
    fn host(&self) -> HostScene {
        HostScene {
            scene: self.switcher.scene,
            resolution_scale: ResolutionScale::ONE,
            kind: AuthoredSceneKind::Switcher,
        }
    }

    /// `layer` into `graph`, showing its clips among `winning`, its image composited over `below`
    /// through its blend, placed by `lowering`: the composite, and its warnings.
    fn lower_layer<'a>(
        &'a self,
        graph: &mut HirGraph,
        lowering: &mut SceneLowering<'a>,
        (layer, winning): (&'a Layer, &BTreeMap<GridCell, &Clip>),
        below: OutputPin<TypedAtConstruction>,
    ) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
        let (shown, mut warnings) = self.place_switcher(graph, layer, winning)?;
        // Its default is nested once the library holds it, as a graph's input's is.
        let blend = (layer.nested.get(&blend_input())).ok_or_else(|| {
            user_error!("the layer '{}' has no blend yet", layer.name)
                .fix("wait for the library to load its default blend")
        })?;
        let scene = blend.placement.scene(&self.scenes)?;
        let interface = scene.interface().ready_or_error()?;
        let output = feeding_output(blend, ArchetypePart::BlendOutput, interface)?;
        let playing = |part| input_playing(interface, part, &blend.placement);
        let passed = BTreeMap::from([
            (
                playing(ArchetypePart::BlendOver)?,
                Wire::new(shown, None, None),
            ),
            (
                playing(ArchetypePart::BlendUnder)?,
                Wire::new(below, None, None),
            ),
        ]);
        let (composite, blend_warnings) = lowering.place_off_canvas_reading(
            graph,
            &blend.placement,
            (&output, &SlotPath::of_slot(blend_input())),
            passed,
        )?;
        warnings.extend(blend_warnings);
        Ok((composite, warnings))
    }

    /// The `HirSwitcher` of `layer` into `graph`, its clips those of `winning` in its cells: the
    /// image it shows, and its warnings.
    fn place_switcher(
        &self,
        graph: &mut HirGraph,
        layer: &Layer,
        winning: &BTreeMap<GridCell, &Clip>,
    ) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
        let inputs = layer_inputs(&self.switcher.settings.columns)?;
        let mut warnings = Vec::new();
        let mut switcher = HirSwitcher::new();
        switcher.label = Some(layer.name.clone());
        switcher.call_site = Some(UiNodePath::of_ui_node(layer.id.as_authored()));
        let selection = self.read_layer_value(graph, layer, &inputs, SELECTION_INPUT)?;
        switcher
            .selection
            .connect(selection.try_typed::<DtyEnum>()?);
        for column in &self.switcher.settings.columns {
            switcher.add_column(column.id.as_authored(), selected_by(column.id))?;
        }
        for clip in winning.values().filter(|clip| clip.cell.layer == layer.id) {
            // An orphaned clip, of a column removed meanwhile, shows nowhere, as one of a layer
            // removed does.
            if !self.switcher.has_cell(clip.cell) {
                continue;
            }
            let column = clip.cell.column;
            let (body, clip_warnings) = self.clip_body(&clip.placement)?;
            warnings.extend(clip_warnings);
            let while_hidden = (clip.while_hidden).unwrap_or(self.switcher.settings.while_hidden);
            // Keyed by its placement, its state follows it from cell to cell.
            let key = Key::of(&clip.placement.id);
            switcher.add_clip(column.as_authored(), key, while_hidden, Box::new(body))?;
        }
        if let Some(transition) = layer.nested.get(&transition_input()) {
            let (body, transition_warnings) = self.transition_body(transition)?;
            warnings.extend(transition_warnings);
            switcher.set_transition(Some(Box::new(body)));
            let duration =
                self.read_layer_value(graph, layer, &inputs, TRANSITION_DURATION_INPUT)?;
            switcher
                .input_pin(TRANSITION_DURATION_INPUT)?
                .connect(duration)?;
        }
        Ok((graph.add_node(switcher).into_output_pin(), warnings))
    }

    /// The value `id` of `layer`, one of `inputs`, read from the value store.
    fn read_layer_value(
        &self,
        graph: &mut HirGraph,
        layer: &Layer,
        inputs: &[InputSlot],
        id: &str,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let slot = (inputs.iter())
            .find(|input| input.contract.id.as_str() == id)
            .with_internal_context(|| format!("a layer holds no value '{id}'"))?;
        let label = format!("{} of {}", slot.label(Dimension::default()), layer.name);
        let declaration = EntryDeclaration::of_slot(slot, label)?;
        let key = ValueKey::AuthoredValue {
            scene: self.switcher.scene,
            of: layer.id.as_authored(),
            slot: SlotPath::of_slot(slot.contract.id.clone()),
        };
        graph.stored_read(key, declaration)
    }

    /// The body of a clip placing `placement`, nothing arriving at its inputs: the image it
    /// shows, and its warnings.
    fn clip_body(&self, placement: &Placement) -> Result<(HirGraph, Vec<Error>)> {
        let scene = placement.scene(&self.scenes)?;
        let interface = scene.interface().ready_or_error()?;
        let output = (interface.shown_image_output())
            .map(|output| output.contract.id.clone())
            .ok_or_else(|| {
                user_error!("the clip '{}' shows no image", placement.label)
                    .fix("place a scene giving an image in the cell")
            })?;
        let mut body = HirGraph::new();
        let mut lowering = SceneLowering::held_in(self.host(), &self.scenes);
        let (shown, warnings) = lowering.place_off_canvas_reading(
            &mut body,
            placement,
            (
                &SlotPath::of_slot(output.clone()),
                &SlotPath::of_slot(output),
            ),
            BTreeMap::new(),
        )?;
        let shown = shown_image_data(&mut body, shown)?;
        body.set_output(shown);
        Ok((body, warnings))
    }

    /// The body of the transition `transition`: the outgoing and the incoming images and the
    /// progress in, fed to its parts, the image it makes out; and its warnings.
    fn transition_body(&self, transition: &NestedUiPlacement) -> Result<(HirGraph, Vec<Error>)> {
        let placement = &transition.placement;
        let scene = placement.scene(&self.scenes)?;
        let interface = scene.interface().ready_or_error()?;
        let output = feeding_output(transition, ArchetypePart::TransitionOutput, interface)?;
        let playing = |part| input_playing(interface, part, placement);
        let mut body = HirGraph::new();
        let from = body.add_parameter::<DtyColorImage>("from");
        let to = body.add_parameter::<DtyColorImage>("to");
        let progress = body.add_parameter::<DtyNumber>("progress");
        let passed = BTreeMap::from([
            (
                playing(ArchetypePart::TransitionFrom)?,
                Wire::new(from.into_output_pin(), None, None),
            ),
            (
                playing(ArchetypePart::TransitionTo)?,
                Wire::new(to.into_output_pin(), None, None),
            ),
            (
                playing(ArchetypePart::TransitionProgress)?,
                Wire::new(progress.into_output_pin(), None, None),
            ),
        ]);
        let mut lowering = SceneLowering::held_in(self.host(), &self.scenes);
        let (shown, warnings) = lowering.place_off_canvas_reading(
            &mut body,
            placement,
            (&output, &SlotPath::of_slot(transition_input())),
            passed,
        )?;
        let shown = shown_image_data(&mut body, shown)?;
        body.set_output(shown);
        Ok((body, warnings))
    }
}

impl SceneFormat for SwitcherScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((
            Interface::clone(self.interface.ready_or_error()?),
            Vec::new(),
        ))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let interface = self.interface.ready_or_error()?;
        let mut graph = HirGraph::new();
        // Its role parameters first, in its interface's order: what a call passes them by.
        graph.declare_parameters_by_id(interface.inputs.iter(), &bound.types)?;
        let warnings = self.lower(&mut graph)?;
        verify_reads_only_declared_roles(&graph, interface)?;
        Ok((graph, warnings))
    }
}

/// `producer` as the ImageData a body or the Switcher gives: a function of a position baked at
/// the render size, as an image Output bakes one.
fn shown_image_data(
    graph: &mut HirGraph,
    producer: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    // Of its own colour ValueType: a `Radiance` clip is converted as a `Color` reader reads it.
    baked_as_image_data(graph, producer, &DataType::RADIANCE_IMAGE, None)
}

/// The output of `interface`, of the scene `nested` places in a layer, playing `part`, which the
/// layer reads: a user error where none does.
fn feeding_output(
    nested: &NestedUiPlacement,
    part: ArchetypePart,
    interface: &Interface,
) -> Result<SlotPath> {
    let label = &nested.placement.label;
    let chosen = nested.chosen_output.as_ref();
    let output = output_feeding(FedInput::Playing(part), label, interface, chosen)?;
    Ok(SlotPath::of_slot(output.contract.id.clone()))
}

/// The input of `interface`, of the scene `placement` places, playing `part`: a user error where
/// none does.
fn input_playing(
    interface: &Interface,
    part: ArchetypePart,
    placement: &Placement,
) -> Result<SlotPath> {
    let input = interface.input_playing(part).ok_or_else(|| {
        user_error!("'{}' has no input playing {part}", placement.label)
            .fix("pick another one in the layer's Inspector")
    })?;
    Ok(SlotPath::of_slot(input.contract.id.clone()))
}
