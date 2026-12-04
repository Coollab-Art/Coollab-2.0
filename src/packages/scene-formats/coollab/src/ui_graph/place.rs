use super::wiring::{
    NodeWires, Target, Wire, connect_and_plug, connect_inputs, converted_producer, plug_unwired,
    unwired_image, wired_slot_type,
};
use super::{
    InputsFrom, UiGraph, UiNode, UiNodeIndex, at_node, interface_of, node_at, renderer_table_input,
};
use crate::ui_node_kind::{graph_ui_node_pin_id, image_working_encoding};
use crate::{
    AuthoredSceneKind, GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, PlacedScene,
    UiNodeKind, VALUE_INPUT, own_ui_node_value_key,
};
use compiler::gpu_helpers::HirBake;
use compiler::hir_graph::HirGraph;
use compiler::ir::UpdateRate;
use compiler::ir::{HirConstant, HirForEachRow};
use compiler::pin::{
    InputPinGroup, IntoOutputPin, OutputPin, OutputPins, PinType, TypedAtConstruction,
};
use compiler::{
    BoundFunction, BoundSlots, convert_implicitly, plug_unwired_value_inputs_with_constants,
};
use runtime::operations::prelude::DataType;
use runtime::{EntryDeclaration, NodeId, UiNodePath};
use scene_format::{Linkage, Scene, SceneId, Scenes};
use slots::{
    Accepts, BoundTypes, Form, InputSlot, Interface, Placement, SlotId, SlotPath, SlotType,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use utils::{Error, OptionExt, Result, ResultExt, unsupported_error, user_error};

/// One scene's UiNodes being lowered: what placing any of them reads - the scene, where it is,
/// what its Input UiNodes give - and the outputs of those placed so far. One per scene lowered,
/// a pack's own included, so every call it places is sited under its packs.
pub(super) struct SceneLowering<'a> {
    pub(super) ui_graph: &'a UiGraph,
    pub(super) scenes: &'a Scenes,
    kind: AuthoredSceneKind,
    /// The pack UiNodes inlining it into the scene compiled, the outermost first, which enclose
    /// each of its UiNodes ([`UiNodePath::enclosing`]); none for the scene compiled itself.
    enclosing: Vec<NodeId>,
    inputs: InputsFrom,
    producers: HashMap<UiNodeIndex, OutputPins>,
}

/// What a scene placing this one feeds into its input `id` while no wire does: a renderer's
/// particles, in a particle scene.
pub(super) struct ImplicitInput<'a> {
    pub id: &'a SlotId,
    pub producer: OutputPin<TypedAtConstruction>,
}

impl<'a> SceneLowering<'a> {
    /// `ui_graph`, a scene of `kind` inlined by the pack UiNodes `enclosing` (none for the scene
    /// compiled), its UiNodes placing the scenes of `scenes` and its Input UiNodes giving what
    /// `inputs` says, none of them placed yet.
    pub(super) fn new(
        ui_graph: &'a UiGraph,
        scenes: &'a Scenes,
        kind: AuthoredSceneKind,
        enclosing: Vec<NodeId>,
        inputs: InputsFrom,
    ) -> Self {
        Self {
            ui_graph,
            scenes,
            kind,
            enclosing,
            inputs,
            producers: HashMap::new(),
        }
    }

    /// The UiNodes `wanted` depend on into `graph`, producers first: their warnings, each
    /// naming its UiNode.
    pub(super) fn lower(
        &mut self,
        graph: &mut HirGraph,
        wanted: &[UiNodeIndex],
    ) -> Result<Vec<Error>> {
        // Dependency-first, so a UiNode's producers already have an address by the time it is
        // added: a `HirGraph` child may only reference earlier children.
        let order = super::upstream_of(self.ui_graph, wanted)?;
        let ui_graph = self.ui_graph;
        let mut warnings = Vec::new();
        for index in order {
            let located = |error: Error| match node_at(ui_graph, index) {
                Ok(node) => at_node(node)(error),
                Err(_) => error.context("the node '?'"),
            };
            let node_warnings = self
                .place_ui_node(graph, index)
                .map_err(|error| located(error.context("building it")))?;
            warnings.extend(node_warnings.into_iter().map(located));
        }
        Ok(warnings)
    }

    /// The outputs of the UiNode at `index`, once placed.
    pub(super) fn built(&self, index: UiNodeIndex) -> Option<&OutputPins> {
        self.producers.get(&index)
    }

    pub(super) fn ui_node(&self, index: UiNodeIndex) -> Result<&'a UiNode> {
        node_at(self.ui_graph, index)
    }

    /// One UiNode into the graph, its outputs recorded: its warnings.
    fn place_ui_node(&mut self, graph: &mut HirGraph, index: UiNodeIndex) -> Result<Vec<Error>> {
        let ui_node = self.ui_node(index)?;
        let (outputs, warnings) = match &ui_node.kind {
            UiNodeKind::Scene(_) => self.place_scene(graph, index, None)?,
            UiNodeKind::Input(input) => {
                let producer = match &self.inputs {
                    InputsFrom::Parameters(parameters) => parameters
                        .get(&input.id)
                        .cloned()
                        .with_internal_context(|| {
                            format!("the input '{}' has no parameter", input.id)
                        })?,
                    InputsFrom::Defaults => self.input_default(graph, index, input)?,
                };
                (
                    OutputPins::new(vec![(GRAPH_UI_NODE_PIN.to_owned(), producer)]),
                    Vec::new(),
                )
            }
            // The graph's parameter playing it: what its caller passes, or for
            // the graph shown on its own, its driver.
            UiNodeKind::InheritedInput(input) => (
                OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    graph.role_parameter(&input.role),
                )]),
                Vec::new(),
            ),
            UiNodeKind::Value(value) => (
                OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    self.read_own_value_slot(graph, index, &value.label)?,
                )]),
                Vec::new(),
            ),
            UiNodeKind::Output(output) => self.place_output(graph, index, output)?,
            // A particle scene lowers them itself (`particles/lowering.rs`).
            UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => {
                return Err(user_error!("it belongs in a particle scene only")
                    .fix("delete it, or move it into a particle scene"));
            }
        };
        self.producers.insert(index, outputs);
        Ok(warnings)
    }

    /// What the Input UiNode at `index`, declaring `input`, gives with nothing
    /// to feed it, its graph shown on its own: an image transparent, a value the
    /// default set on it ([`Self::read_own_value_slot`]).
    fn input_default(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        input: &InputDeclaration,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        if input.slot_type.is_image() {
            return Ok(unwired_image(graph).into_output_pin());
        }
        self.read_own_value_slot(graph, index, &input.label)
    }

    /// Adds to `graph` a read of the value set on the input [`VALUE_INPUT`]
    /// of the Value or Input UiNode at `index`, labelled `label`: an entry of the
    /// value store, which the app writes again whenever it is edited - never a
    /// constant, so editing it never recompiles - as an unwired input of any
    /// UiNode is read. A user error when a wire goes into it.
    fn read_own_value_slot(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        label: &str,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let ui_node = self.ui_node(index)?;
        let interface = interface_of(&ui_node.kind, self.scenes)?;
        let slot = interface
            .input(VALUE_INPUT)
            .internal_context("a Value or an Input of a value has an input holding it")?;
        self.verify_own_value_slot_unwired(index, &interface)?;
        let declaration = EntryDeclaration {
            data_type: DataType::Slot(slot.contract.slot_type()),
            label: label.to_owned(),
            default: slot
                .default
                .clone()
                .internal_context("the input holding a value has a default")?,
        };
        graph.stored_read(
            own_ui_node_value_key(self.ui_graph.scene, ui_node.id),
            declaration,
        )
    }

    /// A user error when a wire goes into an input of the UiNode at `index`, of
    /// `interface`, that takes none - its [`VALUE_INPUT`] - as its placement
    /// refuses it.
    fn verify_own_value_slot_unwired(
        &self,
        index: UiNodeIndex,
        interface: &Interface,
    ) -> Result<()> {
        let wired: BTreeSet<&SlotId> = (self.ui_graph.connections.iter())
            .filter(|wire| wire.to == index)
            .map(|wire| &wire.to_input.slot)
            .collect();
        interface.placement(|id| {
            let contract = &interface.input(id.as_str())?.contract;
            wired.contains(id).then(|| contract.slot_type())
        })?;
        Ok(())
    }

    /// What the Output UiNode at `index`, declaring `output`, gives: what is
    /// wired into it, plugged as a wire into an input of its type is. A user
    /// error when nothing is.
    fn place_output(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        output: &OutputDeclaration,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let wired = self.wires_into(graph, index)?;
        let path = SlotPath::of_slot(graph_ui_node_pin_id());
        let Some(wire) = wired.get(&path) else {
            return Err(
                user_error!("nothing is wired into the output '{}'", output.label)
                    .fix("wire what the scene gives into it, or delete it"),
            );
        };
        let interface = interface_of(&self.ui_node(index)?.kind, self.scenes)?;
        let accepts = match output.slot_type.as_leaf() {
            Some(leaf) if leaf.is_image() => Some(Accepts::only(image_working_encoding(leaf)?)),
            _ => None,
        };
        let target = Target {
            slot_type: &output.slot_type,
            contract: interface.input_contract_at(&path),
            accepts,
        };
        let (mut producer, warning) = converted_producer(graph, wire, &target, &path)?;
        // A graph's output crosses into its caller, which no ValueFunction does: one wired into
        // an image Output is baked into it, as an input requiring stored data bakes it (a shape
        // drawn, as a colour).
        if let PinType::ValueFunction(function) = producer.pin_type()
            && output.slot_type.is_image()
        {
            let mut bake = HirBake::read_by(&function, &DataType::Slot(output.slot_type.clone()))?;
            bake.function.connect(producer)?;
            producer = graph.add_node(bake);
        }
        // A value of a subtype plugs as it is, the compiler converting it where
        // an input reads it: none reads a graph's output, so it is converted
        // here, to the type the output declares. An image of a subtype is
        // returned as it is: it carries its encoding.
        let declared = DataType::Slot(output.slot_type.clone());
        if !output.slot_type.is_image() && producer.pin_type().as_data() != Some(&declared) {
            producer = convert_implicitly(graph, producer, declared)?;
        }
        Ok((
            OutputPins::new(vec![(GRAPH_UI_NODE_PIN.to_owned(), producer)]),
            warning.into_iter().collect(),
        ))
    }

    /// The scene UiNode at `index` into the graph, its inputs wired, fed by `implicit` or
    /// filled in, its call sited at its path: its outputs, and its scene's interface warnings.
    pub(super) fn place_scene(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        implicit: Option<ImplicitInput>,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let ui_node = self.ui_node(index)?;
        let placed_scene = (ui_node.kind.as_placed_scene()).internal_context("placing no scene")?;
        let scene = self.scenes.get(placed_scene.scene)?;
        let interface = scene.interface()?;
        let role_defaults = self.role_default_types(
            scene,
            &placed_scene.picks,
            &|input| is_wired(self.ui_graph, index, input),
            &mut Vec::new(),
        )?;
        // No UiNode name in these errors: `lower` adds it.
        let (wired, placement) = self
            .wired_placement(graph, index, interface, implicit.as_ref(), &role_defaults)
            .map_err(|error| {
                // A renderer draws its particle scene's particles while nothing is wired into
                // it - here, in a graph, it draws nothing.
                let draws_nothing = self.kind == AuthoredSceneKind::Graph
                    && renderer_table_input(interface)
                        .is_some_and(|table| !is_wired(self.ui_graph, index, &table.contract.id));
                if draws_nothing {
                    error.fix(
                        "to make particles, add a particle scene (the scene bar's + > Particles) and place this node there: it draws that scene's particles",
                    )
                } else {
                    error
                }
            })?;
        let bound = bound_slots_of(self.scenes, placed_scene, interface, &placement)?;
        let update_rate = ui_node
            .update_rate
            .map(|rate| graph.add_node(HirConstant::new(rate.clone())));
        let (placed, mut warnings) = scene.place(&ui_node.instance_label, &bound, update_rate)?;
        let wiring = NodeWires::new(self, ui_node, interface, &wired);
        let outputs = match placed {
            Linkage::Called(mut call) => {
                call.call_site = Some(UiNodePath::inside(&self.enclosing, ui_node.id));
                if let Some(implicit) = implicit {
                    call.input_pin(implicit.id.as_str())?
                        .connect(implicit.producer)?;
                }
                if placement.is_per_row() {
                    let mut call = HirForEachRow::new(call, &placement.rows_read)?;
                    warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
                    call.add_split(graph)?
                } else {
                    warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
                    graph.add_node(call)
                }
            }
            Linkage::Inlined(mut inlined) => {
                // An inlined scene steps with the graph placing it.
                if ui_node.update_rate != UpdateRate::EveryFrame {
                    return Err(user_error!(
                        "'{}' sets its own update rate, which a Brick does not take: it is computed wherever it is read",
                        ui_node.instance_label
                    )
                    .fix("set it to update every frame"));
                }
                if placement.is_per_row() {
                    return Err(unsupported_error!(
                        "applying '{}' to each row of a Table",
                        scene.name()
                    ));
                }
                if let Some(implicit) = implicit {
                    inlined
                        .input_pin(implicit.id.as_str())?
                        .connect(implicit.producer)?;
                }
                // The defaults before the values: a role input of a single value places a
                // function too.
                warnings.extend(connect_inputs(graph, &mut inlined, &wiring)?);
                self.plug_default_functions(
                    graph,
                    &mut inlined,
                    scene,
                    &placed_scene.picks,
                    &mut Vec::new(),
                )?;
                plug_unwired(graph, &mut inlined, &wiring)?;
                graph.add_node(inlined)
            }
        };
        Ok((outputs, warnings))
    }

    /// Plugs each function input of `inlined`, of `scene`, nothing is wired into, and each role
    /// input of a single value naming one, with the default function it names
    /// ([`slots::InputSlot::default_function`]), the scene its holder resolved it to inlined
    /// there ([`Scene::default_function`]); a user error naming one that names none, a function
    /// of a type no function stands in for - or with the scene `picks` names for it, picked by
    /// the UiNode placing `scene` in its place. `placing` are the defaults being placed, the
    /// outermost first, to refuse one placing itself.
    fn plug_default_functions(
        &self,
        graph: &mut HirGraph,
        inlined: &mut HirGraph,
        scene: &Scene,
        picks: &BTreeMap<SlotId, SceneId>,
        placing: &mut Vec<SceneId>,
    ) -> Result<()> {
        let interface = scene.interface()?;
        let unwired: Vec<(&InputSlot, String)> = (inlined.input_pins().iter())
            .filter(|pin| pin.from().is_none())
            .filter_map(|pin| Some((interface.input(pin.name())?, pin.name().to_owned())))
            // Any other single value is plugged with its value.
            .filter(|(slot, _)| {
                (slot.contract.leaf()).is_some_and(|leaf| *leaf.slot_type.form() != Form::Value)
                    || places_a_role_default(slot)
            })
            .collect();
        for (slot, input) in unwired {
            if let Some(&picked) = picks.get(&slot.contract.id) {
                let producer = self
                    .placed_default_function(graph, picked, placing)
                    .with_context(|| format!("placing the scene picked for the input '{input}'"))
                    .fix(format!("pick another scene for '{}'", slot.label()))?;
                inlined.input_pin(&input)?.connect(producer)?;
                continue;
            }
            let Some(path) = &slot.default_function else {
                return Err(user_error!(
                    "nothing is wired into '{}', a {} no function stands in for",
                    slot.label(),
                    slot.contract.slot_type()
                )
                .fix("wire a function into it"));
            };
            let default = scene.default_function(&slot.contract.id).ok_or_else(|| {
                user_error!("the project holds no copy of '{path}', its default function")
                    .fix("wire a function into it, or place it from the library again")
            });
            let producer = default
                .and_then(|default| self.placed_default_function(graph, default, placing))
                .with_context(|| format!("placing the default of the input '{input}'"))?;
            inlined.input_pin(&input)?.connect(producer)?;
        }
        Ok(())
    }

    /// The scene `id` inlined into `graph` as a default function, its value inputs at their
    /// defaults and its function inputs at their own defaults: its output.
    fn placed_default_function(
        &self,
        graph: &mut HirGraph,
        id: SceneId,
        placing: &mut Vec<SceneId>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let scene = self.scenes.get(id)?;
        if placing.contains(&id) {
            let names: Vec<&str> = (placing.iter())
                .filter_map(|outer| Some(self.scenes.get(*outer).ok()?.name()))
                .collect();
            return Err(user_error!(
                "the default function '{}' places itself, through {}",
                scene.name(),
                names.join(", then ")
            )
            .fix(format!(
                "declare another default in '{}', or none",
                scene.name()
            )));
        }
        placing.push(id);
        let role_defaults =
            self.role_default_types(scene, &BTreeMap::new(), &|_| false, placing)?;
        let bound = BoundSlots {
            types: (scene.interface()?)
                .placement(|input| role_defaults.get(input).cloned())?
                .bound_types,
            functions: BTreeMap::new(),
        };
        let (placed, _) = scene.place(scene.name(), &bound, UpdateRate::EveryFrame)?;
        let Linkage::Inlined(mut inlined) = placed else {
            return Err(unsupported_error!(
                "the default function '{}', which is not a Brick",
                scene.name()
            ));
        };
        self.plug_default_functions(graph, &mut inlined, scene, &BTreeMap::new(), placing)?;
        placing.pop();
        // Nothing edits them: no UiNode shows the default (`309-Default Functions.md`).
        plug_unwired_value_inputs_with_constants(graph, &mut inlined)?;
        graph.add_node(inlined).output_pin()
    }

    /// The type of the default function each role input of a single value of `scene` places, by
    /// input, where `is_wired` says nothing is wired into it: what its placement lifts, or reads
    /// by the domain rule - the scene `picks` names for it, else its default. `placing` are the
    /// defaults being placed: one placing itself is left out, for
    /// [`Self::placed_default_function`] to refuse.
    fn role_default_types(
        &self,
        scene: &Scene,
        picks: &BTreeMap<SlotId, SceneId>,
        is_wired: &dyn Fn(&SlotId) -> bool,
        placing: &mut Vec<SceneId>,
    ) -> Result<BTreeMap<SlotId, SlotType>> {
        let Ok(interface) = scene.interface() else {
            return Ok(BTreeMap::new());
        };
        let mut types = BTreeMap::new();
        for slot in (interface.inputs.iter()).filter(|slot| places_a_role_default(slot)) {
            let id = &slot.contract.id;
            let Some(default) = (picks.get(id).copied()).or_else(|| scene.default_function(id))
            else {
                continue;
            };
            if is_wired(id) || placing.contains(&default) {
                continue;
            }
            let default_scene = self.scenes.get(default)?;
            placing.push(default);
            let its_defaults =
                self.role_default_types(default_scene, &BTreeMap::new(), &|_| false, placing)?;
            placing.pop();
            let placement =
                (default_scene.interface()?).placement(|input| its_defaults.get(input).cloned())?;
            if let Some(Some(output)) = placement.output_types.first() {
                types.insert(id.clone(), output.clone());
            }
        }
        Ok(types)
    }

    /// What is wired into the UiNode at `index`, placing a scene of `interface`, and its
    /// placement: each generic input bound to the type of what is wired into it whole - an
    /// output of a UiNode placed before it, and so already bound - or what `implicit` feeds into
    /// it, or for an input nothing is wired into, the type of the default function `role_defaults`
    /// says it places.
    pub(super) fn wired_placement(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        interface: &Interface,
        implicit: Option<&ImplicitInput>,
        role_defaults: &BTreeMap<SlotId, SlotType>,
    ) -> Result<(BTreeMap<SlotPath, Wire>, Placement)> {
        let wired = self.wires_into(graph, index)?;
        let implicit_type = match implicit {
            Some(implicit) => Some((
                implicit.id,
                (implicit.producer.pin_type().slot_type())
                    .internal_context("an implicit input fed no slot type")?,
            )),
            None => None,
        };
        let placement = interface.placement(|input| match &implicit_type {
            Some((id, slot_type)) if *id == input => Some(slot_type.clone()),
            _ => wired_slot_type(&wired, input).or_else(|| role_defaults.get(input).cloned()),
        })?;
        Ok((wired, placement))
    }
}

/// Whether `slot` is a role input of a single value placing a default function while nothing is
/// wired into it: what its code then lifts, or reads by the domain rule.
fn places_a_role_default(slot: &InputSlot) -> bool {
    slot.default_function.is_some()
        && slot.contract.plays_an_input_part()
        && (slot.contract.leaf()).is_some_and(|leaf| *leaf.slot_type.form() == Form::Value)
}

/// Whether a wire goes into the input `slot` of the UiNode at `index` of `ui_graph`, whole or
/// into one of its members.
pub(super) fn is_wired(ui_graph: &UiGraph, index: UiNodeIndex, slot: &SlotId) -> bool {
    (ui_graph.connections.iter()).any(|wire| wire.to == index && wire.to_input.slot == *slot)
}

/// What `placed_scene`, placing a scene of `interface` as `placement` says,
/// binds it to: its types, and the scene picked for each of its function
/// slots.
fn bound_slots_of(
    scenes: &Scenes,
    placed_scene: &PlacedScene,
    interface: &Interface,
    placement: &Placement,
) -> Result<BoundSlots> {
    Ok(BoundSlots {
        functions: picked_functions(
            scenes,
            &placed_scene.picks,
            interface,
            &placement.bound_types,
        )?,
        types: placement.bound_types.clone(),
    })
}

/// The scene `picks` names for each function slot of `interface`, at a
/// placement binding its generic inputs `bound_types`. A user error on a
/// slot with no scene picked, or one gone, or that does not load or fit the
/// slot.
fn picked_functions(
    scenes: &Scenes,
    picks: &BTreeMap<SlotId, SceneId>,
    interface: &Interface,
    bound_types: &BoundTypes,
) -> Result<BTreeMap<SlotId, BoundFunction>> {
    let mut functions = BTreeMap::new();
    for slot in &interface.functions {
        let Some(&picked) = picks.get(&slot.id) else {
            return Err(user_error!("no scene is picked for '{}'", slot.label())
                .fix("pick one in its dropdown"));
        };
        let Some(name) = scenes.name(picked) else {
            return Err(
                user_error!("the scene picked for '{}' is gone", slot.label())
                    .fix("pick another one in its dropdown"),
            );
        };
        let picked_as = || format!("'{name}', picked for '{}'", slot.label());
        let scene = scenes.get(picked)?;
        let picked_interface = scene.interface().with_context(picked_as)?;
        slot.constraint
            .fit(picked_interface, bound_types)
            .with_context(|| format!("{} does not fit it", picked_as()))
            .fix("pick another scene in its dropdown")?;
        let callee = (scene.callee_for(&BoundSlots::default()))
            .with_context(picked_as)
            .fix("pick another scene in its dropdown")?;
        let function = BoundFunction::new(picked_interface.clone(), callee)?;
        functions.insert(slot.id.clone(), function);
    }
    Ok(functions)
}
