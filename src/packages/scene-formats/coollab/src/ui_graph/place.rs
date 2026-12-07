use super::wiring::{
    NodeWires, Target, Wire, connect_and_plug, converted_producer, unwired_image, wired_slot_type,
};
use super::{
    InputsFrom, UiGraph, UiNode, UiNodeIndex, at_node, interface_of, node_at, owned_by,
    renderer_table_input,
};
use crate::default_function::places_a_function;
use crate::graph_scene::returned_function_type;
use crate::ui_node_kind::{graph_ui_node_pin_id, image_working_storage};
use crate::{
    AuthoredSceneKind, GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, UiNodeKind,
    VALUE_INPUT, own_ui_node_value_key,
};
use compiler::hir_graph::HirGraph;
use compiler::ir::UpdateRate;
use compiler::ir::{HirAsImage, HirConstant, HirForEachRow, ValueFunctionType};
use compiler::particles::{carried_shape, shape_member_contract};
use compiler::pin::{
    InputPinGroup, IntoOutputPin, OutputPin, OutputPins, PinType, TypedAtConstruction,
    baked_image_type,
};
use compiler::{BoundFunction, BoundSlots, OutputsAs, convert_implicitly};
use runtime::operations::prelude::DataType;
use runtime::{EntryDeclaration, NodeId, UiNodePath};
use scene_format::{Scene, SceneId, Scenes};
use slots::{
    AcceptedEncodings, BoundTypes, DefaultFunction, DefaultInput, Dimension, FunctionSignature,
    InputKind, InputSlotContract, Interface, LibraryEntryId, OutputSlotContract, Passability,
    PassedAsFunction, Placement, Role, SlotId, SlotPath,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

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
    producers: HashMap<UiNodeIndex, Placed>,
    /// The UiNode previewed, which the root shows as the function of its role inputs where that
    /// function is plotted or shown as a ramp (`compiler::is_shown_as_a_plot_or_ramp`): a Sine
    /// previewed plots its wave.
    // TODO(Functions) the preview root as a reader with an input contract - a function of one
    // number, shown as a plot or a ramp - read through `function_read_by` like any other reader,
    // instead of a field of its own; needs an `AcceptedEncodings` kind for it.
    pub(super) previewed: Option<UiNodeIndex>,
    /// The owners whose owned UiNodes are being placed, the outermost first: an owner owned,
    /// through its own, by an owned UiNode it is placing is refused.
    placing_owned_of: Vec<UiNodeIndex>,
}

/// What a UiNode placed gives.
pub(super) struct Placed {
    pub(super) outputs: OutputPins,
    /// A Brick as the function of its role inputs, decided by what the user wired into it alone,
    /// which a wire reads in place of its value where its reader takes that function.
    pub(super) passed_as_function: Option<PassedAsFunction>,
    /// That function, built only where a wire reads it.
    pub(super) function: Option<OutputPin<TypedAtConstruction>>,
}

impl Placed {
    fn outputs(outputs: OutputPins) -> Self {
        Self {
            outputs,
            passed_as_function: None,
            function: None,
        }
    }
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
            previewed: None,
            placing_owned_of: Vec::new(),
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
                .place_ui_node(graph, index, None)
                .map_err(|error| located(error.context("building it")))?;
            warnings.extend(node_warnings.into_iter().map(located));
        }
        Ok(warnings)
    }

    /// The outputs of the UiNode at `index`, once placed.
    pub(super) fn built(&self, index: UiNodeIndex) -> Option<&OutputPins> {
        Some(&self.placed(index)?.outputs)
    }

    /// What the UiNode at `index` gives, once placed.
    pub(super) fn placed(&self, index: UiNodeIndex) -> Option<&Placed> {
        self.producers.get(&index)
    }

    pub(super) fn ui_node(&self, index: UiNodeIndex) -> Result<&'a UiNode> {
        node_at(self.ui_graph, index)
    }

    /// One UiNode into the graph, its outputs recorded, its role inputs inheriting what
    /// `inherited` says: its warnings. One fed only to inputs taking a scene as a function is
    /// compiled into the scene calling it, never placed - unless it is previewed.
    fn place_ui_node(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        inherited: Option<&Inherited>,
    ) -> Result<Vec<Error>> {
        if self.previewed != Some(index) && self.feeds_only_function_inputs(index)? {
            return Ok(Vec::new());
        }
        let ui_node = self.ui_node(index)?;
        let (placed, warnings) = match &ui_node.kind {
            UiNodeKind::Scene(_) => self.place_scene(graph, index, None, inherited)?,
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
                    Placed::outputs(OutputPins::new(vec![(
                        GRAPH_UI_NODE_PIN.to_owned(),
                        producer,
                    )])),
                    Vec::new(),
                )
            }
            // The graph's parameter playing it: what its caller passes, or for
            // the graph shown on its own, its driver.
            UiNodeKind::InheritedInput(input) => (
                Placed::outputs(OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    graph.role_parameter(&input.role),
                )])),
                Vec::new(),
            ),
            UiNodeKind::Value(value) => (
                Placed::outputs(OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    self.read_own_value_slot(graph, index, &value.label)?,
                )])),
                Vec::new(),
            ),
            UiNodeKind::Output(output) => {
                let (outputs, warnings) = self.place_output(graph, index, output)?;
                (Placed::outputs(outputs), warnings)
            }
            // A particle scene lowers them itself (`particles/lowering.rs`).
            UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => {
                return Err(user_error!("it belongs in a particle scene only")
                    .fix("delete it, or move it into a particle scene"));
            }
        };
        self.producers.insert(index, placed);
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
            default: (slot.fields(Dimension::Two).default.clone())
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
        interface.placement(None, |id| {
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
        let returned = returned_function_type(self.ui_graph, self.scenes, index, output)?;
        // An Output returning a function reads none: its own pin is of a single value, which some
        // ValueTypes have no storage for.
        let interface = match returned {
            Some(_) => None,
            None => Some(interface_of(&self.ui_node(index)?.kind, self.scenes)?),
        };
        let wired = self.wires_into(graph, index, interface.as_deref())?;
        let path = SlotPath::of_slot(graph_ui_node_pin_id());
        let Some(wire) = wired.get(&path) else {
            return Err(
                user_error!("nothing is wired into the output '{}'", output.label)
                    .fix("wire what the scene gives into it, or delete it"),
            );
        };
        let Some(interface) = interface else {
            let function = returned.as_ref().internal_context("no function returned")?;
            let returned_type = ValueFunctionType::in_working_encoding(function)?.pin_type();
            let wired_type = wire.producer.pin_type();
            if wired_type != returned_type {
                // TODO(Compiler) a function computed in another encoding than its ValueType's
                // working one, converted where it is returned: no Brick computes one yet.
                return Err(unsupported_error!(
                    "returning a {wired_type} from the output '{}', which returns a {returned_type}",
                    output.label
                ));
            }
            let outputs = vec![(GRAPH_UI_NODE_PIN.to_owned(), wire.producer.clone())];
            return Ok((OutputPins::new(outputs), Vec::new()));
        };
        let accepts = match output.slot_type.as_leaf() {
            Some(leaf) if leaf.is_image() => Some(AcceptedEncodings::only(
                image_working_storage(leaf)?.encoding(),
            )),
            _ => None,
        };
        let target = Target {
            pin_type: DataType::Slot(output.slot_type.clone()).into(),
            contract: interface.input_contract_at(&path),
            accepts,
            // An Output UiNode requires no storage: it bakes at the render size.
            size_inputs: &[],
        };
        let (mut producer, _, warning) = converted_producer(graph, wire, &target, &path)?;
        // A graph's output crosses into its caller, which no ValueFunction does: one wired into
        // an image Output is given as the image it is baked into at the render size
        // (`insert_bakes`), as an input requiring stored data bakes it (a shape drawn, as a
        // colour).
        if let PinType::ValueFunction(function) = producer.pin_type()
            && output.slot_type.is_image()
        {
            let declared = DataType::Slot(output.slot_type.clone());
            let mut baked = HirAsImage::at_render_size(baked_image_type(&function, &declared)?)?;
            baked.image.connect(producer)?;
            producer = graph.add_node(baked);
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

    /// The scene UiNode at `index` into the graph, its inputs wired - the UiNodes it owns
    /// placed first, inheriting from it -, fed by `implicit` or filled in, its role inputs
    /// inheriting what `inherited` says, its call sited at its path: what it gives, and its
    /// scene's interface warnings.
    pub(super) fn place_scene(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        implicit: Option<ImplicitInput>,
        inherited: Option<&Inherited>,
    ) -> Result<(Placed, Vec<Error>)> {
        let ui_node = self.ui_node(index)?;
        let placed_scene = (ui_node.kind.as_placed_scene()).internal_context("placing no scene")?;
        let scene = self.scenes.get(placed_scene.scene)?;
        let interface = scene.interface().ready_or_error()?;
        let owned = owned_by(self.ui_graph, ui_node.id);
        let is_owned = |from: UiNodeIndex| owned.iter().any(|(index, _)| *index == from);
        // The user's wires, which alone decide whether it is passed as a function: its role
        // inputs' defaults are only for what reads its value, which a wire passing the Brick as
        // a function does not.
        let user_wired =
            self.wires_into_from(graph, index, Some(interface), |from| !is_owned(from))?;
        let particles = drawn_particles(interface, &user_wired, implicit.as_ref())
            .or_else(|| inherited.and_then(|inherited| inherited.particles.clone()));
        let mut warnings = self.place_owned(graph, &owned, &Inherited { particles })?;
        let mut wired = user_wired.clone();
        wired.extend(self.wires_into_from(graph, index, Some(interface), is_owned)?);
        let particles = drawn_particles(interface, &wired, implicit.as_ref())
            .or_else(|| inherited.and_then(|inherited| inherited.particles.clone()));
        if let Some(particles) = &particles {
            let unset = |id: &SlotId| {
                !ui_node.values_set_by_owner.contains_key(id)
                    && !wired.contains_key(&SlotPath::of_slot(id.clone()))
            };
            let shapes = particle_shapes(graph, interface, particles, unset)?;
            wired.extend(shapes);
        }
        let wired_type = |input: &SlotId| wired_slot_type(&user_wired, input);
        let dimension = (interface.bound_dimension(None, wired_type)?).unwrap_or_default();
        let passed_as_function =
            interface.passed_as_function(&ui_node.instance_label, dimension, wired_type);
        // A renderer draws its particle scene's particles while nothing is wired into it - here,
        // in a graph, it draws nothing, nor has the defaults its particle scene gives it.
        let draws_nothing = self.kind == AuthoredSceneKind::Graph
            && renderer_table_input(interface)
                .is_some_and(|table| !is_wired(self.ui_graph, index, &table.contract.id));
        let pointing_to_a_particle_scene = |error: Error| {
            if draws_nothing {
                error.fix(
                    "to make particles, add a particle scene (the scene bar's + > Particles) and place this node there: it draws that scene's particles",
                )
            } else {
                error
            }
        };
        // No UiNode name in these errors: `lower` adds it.
        verify_functions_wired((interface, scene), &wired).map_err(pointing_to_a_particle_scene)?;
        let placement = placement_of(interface, &wired, implicit.as_ref())
            .map_err(pointing_to_a_particle_scene)?;
        let bound = self.bound_slots_of(index, interface, &placement)?;
        let update_rate = ui_node
            .update_rate
            .map(|rate| graph.add_node(HirConstant::new(rate.clone())));
        let (mut call, scene_warnings) =
            scene.place(&ui_node.instance_label, &bound, update_rate)?;
        warnings.extend(scene_warnings);
        let wiring = NodeWires::new(self, ui_node, interface, &wired);
        call.call_site = Some(UiNodePath::inside(&self.enclosing, ui_node.id));
        if let Some(implicit) = implicit {
            call.input_pin(implicit.id.as_str())?
                .connect(implicit.producer)?;
        }
        let outputs = if placement.is_per_row() {
            let mut call = HirForEachRow::new(call, &placement.rows_read)?;
            warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
            call.add_split(graph)?
        } else {
            warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
            graph.add_node(call)
        };
        let function = match &passed_as_function {
            Some(passed) if self.is_read_as_function(index, passed) => {
                Some(self.place_as_function(graph, ui_node, scene, &wired, &bound, passed)?)
            }
            Some(_) | None => None,
        };
        let placed = Placed {
            outputs,
            passed_as_function,
            function,
        };
        Ok((placed, warnings))
    }

    /// The Brick `scene`, which `ui_node` places, as the function of its role inputs `passed`
    /// says: its other inputs wired as `wired` wires them, bound to `bound`. Its warnings are its
    /// value's.
    fn place_as_function(
        &self,
        graph: &mut HirGraph,
        ui_node: &UiNode,
        scene: &Scene,
        wired: &BTreeMap<SlotPath, Wire>,
        bound: &BoundSlots,
        passed: &PassedAsFunction,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let interface = scene.interface().ready_or_error()?;
        let Passability::Passable(function_type) = &passed.passability else {
            return Err(internal_error!(
                "'{}' is read as a function, which it cannot be passed as",
                ui_node.instance_label
            ));
        };
        let mut function = scene.place_as_function_of_role_inputs(
            &ui_node.instance_label,
            bound,
            function_type,
        )?;
        // Its role inputs are its arguments: what is wired into them is their default, never read.
        let parameters: BTreeMap<SlotPath, Wire> = (wired.iter())
            .filter(|(path, _)| {
                (interface.input(path.slot.as_str()))
                    .is_none_or(|input| input.contract.input_kind() != InputKind::Role)
            })
            .map(|(path, wire)| (path.clone(), wire.clone()))
            .collect();
        let wiring = NodeWires::new(self, ui_node, interface, &parameters);
        connect_and_plug(graph, &mut function, &wiring)?;
        graph.add_node(function).output_pin()
    }

    /// The UiNodes `owned` - each owned by the UiNode being placed, with the input it feeds -
    /// into the graph, their role inputs inheriting what `inherited` says: their warnings.
    fn place_owned(
        &mut self,
        graph: &mut HirGraph,
        owned: &[(UiNodeIndex, &SlotId)],
        inherited: &Inherited,
    ) -> Result<Vec<Error>> {
        let mut warnings = Vec::new();
        for &(index, input) in owned {
            if self.producers.contains_key(&index) {
                continue;
            }
            if self.placing_owned_of.contains(&index) {
                return Err(internal_error!(
                    "a node owns itself, through the nodes it owns"
                ));
            }
            let ui_node = self.ui_node(index)?;
            self.placing_owned_of.push(index);
            let placed = self.place_ui_node(graph, index, Some(inherited));
            self.placing_owned_of.pop();
            let placed = placed.with_context(|| {
                format!(
                    "placing '{}', the function of its input '{input}'",
                    ui_node.instance_label
                )
            })?;
            warnings.extend(placed.into_iter().map(at_node(ui_node)));
        }
        Ok(warnings)
    }

    /// What each input of a scene of `interface` placing a function while nothing is wired into
    /// it ([`places_a_function`]) and `wired` wires nothing into is fed, as a wire into it: its
    /// default function ([`slots::InputSlot::default_function`]), nested defaults included, each
    /// entry the scene `resolver` resolves it to - what its holder resolved it to
    /// ([`Scene::resolved_entry`]) -, placed in `graph`. A user error where none stands in for
    /// its type. `particles` is the Table a renderer placing them draws, whose shape an input of
    /// theirs playing `particle_shape` reads (`Role::ParticleShape`). What places the defaults
    /// no UiNode owns: the implicit renderer's.
    pub(super) fn wired_default_functions(
        &self,
        graph: &mut HirGraph,
        (interface, resolver): (&Interface, Resolver),
        wired: &BTreeMap<SlotPath, Wire>,
        particles: Option<&OutputPin<TypedAtConstruction>>,
    ) -> Result<Vec<(SlotPath, Wire)>> {
        let mut placing = DefaultPlacing {
            particles,
            placing: Vec::new(),
        };
        let nested = NestedDefaults::none(resolver);
        let scene = (interface, resolver);
        self.placed_defaults(graph, scene, wired, &nested, &mut placing)
    }

    /// [`Self::wired_default_functions`] of a scene of `interface`, those `nested` sets placed in
    /// place of its own defaults.
    fn placed_defaults(
        &self,
        graph: &mut HirGraph,
        (interface, resolver): (&Interface, Resolver),
        wired: &BTreeMap<SlotPath, Wire>,
        nested: &NestedDefaults,
        placing: &mut DefaultPlacing,
    ) -> Result<Vec<(SlotPath, Wire)>> {
        let mut defaults = Vec::new();
        for slot in (interface.inputs.iter()).filter(|slot| places_a_function(slot)) {
            let id = &slot.contract.id;
            let path = SlotPath::of_slot(id.clone());
            if wired.keys().any(|wired| wired.is_at_or_within(&path)) {
                continue;
            }
            let (declared, resolver) = match nested.set_function(id) {
                Some(set) => (set, nested.resolver),
                None => match &slot.default_function {
                    Some(declared) => (declared, resolver),
                    // An image of colours reads transparent, as one stored does
                    // (`plug_unwired`).
                    None if (slot.contract.leaf())
                        .is_some_and(|leaf| leaf.slot_type.is_color_image()) =>
                    {
                        continue;
                    }
                    None => {
                        return Err(user_error!(
                            "nothing is wired into '{}', a {} no function stands in for",
                            slot.label(Dimension::Two),
                            slot.contract.slot_type()
                        )
                        .fix("wire a function into it"));
                    }
                },
            };
            let default = resolver(&declared.entry).ok_or_else(|| {
                user_error!(
                    "the project holds no copy of '{}', its default function",
                    declared.entry
                )
                .fix("wire a function into it, or place it from the library again")
            });
            let (producer, contract) = default
                .and_then(|default| {
                    self.placed_default_function(
                        graph,
                        default,
                        &slot.contract,
                        &NestedDefaults::of(declared, resolver),
                        placing,
                    )
                })
                .with_context(|| format!("placing the default of the input '{id}'"))?;
            defaults.push((path, Wire::of_default(producer, contract)));
        }
        Ok(defaults)
    }

    /// The scene `id` placed in `graph` as a default function of the input `reader`, its inputs
    /// at what `set` sets them to - a value, or a function nested in it -, else at their
    /// defaults, an input playing `particle_shape` reading the shape of the particles drawn: its
    /// output - or the function of its role inputs, where `reader` takes that function, as a wire
    /// passes it (a Keyframes into a function of the age) - and what its scene declares of it.
    fn placed_default_function(
        &self,
        graph: &mut HirGraph,
        id: SceneId,
        reader: &InputSlotContract,
        set: &NestedDefaults,
        placing: &mut DefaultPlacing,
    ) -> Result<(OutputPin<TypedAtConstruction>, Option<OutputSlotContract>)> {
        let scene = self.scenes.get(id)?;
        let interface = scene.interface().ready_or_error()?;
        if let Some(unknown) =
            (set.inputs.keys()).find(|input| interface.input(input.as_str()).is_none())
        {
            return Err(user_error!(
                "the default function '{}' has no input '{unknown}' to set",
                scene.name()
            )
            .fix("set one of its inputs, or none"));
        }
        if placing.placing.contains(&id) {
            let names: Vec<&str> = (placing.placing.iter())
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
        placing.placing.push(id);
        let mut wired: BTreeMap<SlotPath, Wire> = placing.particle_shapes(graph, interface, set)?;
        let own = |entry: &LibraryEntryId| scene.resolved_entry(entry);
        let defaults = self.placed_defaults(graph, (interface, &own), &wired, set, placing);
        placing.placing.pop();
        wired.extend(defaults?);
        let bound = BoundSlots::of_types(placement_of(interface, &wired, None)?.bound_types);
        let contract = (interface.outputs.first()).map(|output| output.contract.clone());
        let wired_type = |input: &SlotId| wired_slot_type(&wired, input);
        let dimension = (interface.bound_dimension(None, wired_type)?).unwrap_or_default();
        let passed = interface.passed_as_function(scene.name(), dimension, wired_type);
        let values = set.values();
        let wiring = NodeWires::of_default_function(interface, &wired, &values);
        if let Some(passed) = passed
            && matches!(passed.function_read_by(reader), Ok(Some(_)))
            && let Passability::Passable(function_type) = &passed.passability
        {
            let mut function =
                scene.place_as_function_of_role_inputs(scene.name(), &bound, function_type)?;
            connect_and_plug(graph, &mut function, &wiring)?;
            return Ok((graph.add_node(function).output_pin()?, contract));
        }
        let (mut call, _) = scene.place(scene.name(), &bound, UpdateRate::EveryFrame)?;
        connect_and_plug(graph, &mut call, &wiring)?;
        Ok((graph.add_node(call).output_pin()?, contract))
    }
}

/// What a default function sets of its entry's inputs ([`slots::DefaultFunction::inputs`]), and
/// the scene resolving the entries the functions nested in it name: the one declaring it.
pub(super) struct NestedDefaults<'a> {
    inputs: &'a BTreeMap<SlotId, DefaultInput>,
    resolver: Resolver<'a>,
}

/// The scene a library entry a default function names resolves to, as its holder resolved it.
pub(super) type Resolver<'a> = &'a dyn Fn(&LibraryEntryId) -> Option<SceneId>;

impl<'a> NestedDefaults<'a> {
    /// Nothing set, for a scene placed as its own defaults say.
    fn none(resolver: Resolver<'a>) -> Self {
        static NONE: BTreeMap<SlotId, DefaultInput> = BTreeMap::new();
        Self {
            inputs: &NONE,
            resolver,
        }
    }

    /// What `declared`, which `resolver` declares, sets.
    fn of(declared: &'a DefaultFunction, resolver: Resolver<'a>) -> Self {
        Self {
            inputs: &declared.inputs,
            resolver,
        }
    }

    /// The function it sets its input `id` to, if any.
    fn set_function(&self, id: &SlotId) -> Option<&'a DefaultFunction> {
        match self.inputs.get(id)? {
            DefaultInput::Function(function) => Some(function),
            DefaultInput::Value(_) => None,
        }
    }

    /// The values it sets, by input.
    fn values(&self) -> BTreeMap<SlotId, serde_json::Value> {
        (self.inputs.iter())
            .filter_map(|(id, input)| match input {
                DefaultInput::Value(value) => Some((id.clone(), value.clone())),
                DefaultInput::Function(_) => None,
            })
            .collect()
    }
}

/// Where a tree of default functions is being placed: the Table of particles the renderer placing
/// it draws, if any, and the defaults being placed, the outermost first, to refuse one placing
/// itself.
pub(super) struct DefaultPlacing<'a> {
    particles: Option<&'a OutputPin<TypedAtConstruction>>,
    placing: Vec<SceneId>,
}

impl DefaultPlacing<'_> {
    /// [`particle_shapes`] of `interface`, into each input `set` sets no value on: none while no
    /// Table of particles is drawn, the input keeping its own default, a Disk.
    fn particle_shapes(
        &self,
        graph: &mut HirGraph,
        interface: &Interface,
        set: &NestedDefaults,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        let Some(particles) = self.particles else {
            return Ok(BTreeMap::new());
        };
        particle_shapes(graph, interface, particles, |id| {
            !set.inputs.contains_key(id)
        })
    }
}

/// What a UiNode's role inputs inherit from the UiNode owning it ([`UiNode::owner`]), as a
/// placement's inherited roles flow into what it places.
pub(super) struct Inherited {
    /// The Table of particles drawn by the renderer owning it, or owning its owner: whose shape
    /// an input playing `particle_shape` reads (`Role::ParticleShape`).
    pub(super) particles: Option<OutputPin<TypedAtConstruction>>,
}

/// A wire into each input of `interface` playing `particle_shape` that `unset` says nothing
/// sets, from the shape `particles` carry; none where they carry none.
fn particle_shapes(
    graph: &mut HirGraph,
    interface: &Interface,
    particles: &OutputPin<TypedAtConstruction>,
    unset: impl Fn(&SlotId) -> bool,
) -> Result<BTreeMap<SlotPath, Wire>> {
    let mut wired = BTreeMap::new();
    for input in &interface.inputs {
        let id = &input.contract.id;
        if input.contract.role != Some(Role::ParticleShape) || !unset(id) {
            continue;
        }
        let Some(shape) = carried_shape(graph, particles) else {
            continue;
        };
        let wire = Wire::of_default(shape?, Some(shape_member_contract()?));
        wired.insert(SlotPath::of_slot(id.clone()), wire);
    }
    Ok(wired)
}

/// A user error where an input of `interface`, `scene`'s, reading a function `wired` wires
/// nothing into: nothing stands in for it, unless it is an image of colours, which reads
/// transparent, or a role input of a single value, which reads its value.
pub(super) fn verify_functions_wired(
    (interface, scene): (&Interface, &Scene),
    wired: &BTreeMap<SlotPath, Wire>,
) -> Result<()> {
    for slot in (interface.inputs.iter()).filter(|slot| places_a_function(slot)) {
        let path = SlotPath::of_slot(slot.contract.id.clone());
        if wired.keys().any(|wired| wired.is_at_or_within(&path)) {
            continue;
        }
        let Some(leaf) = slot.contract.leaf() else {
            continue;
        };
        if let Some(default) = &slot.default_function
            && scene.resolved_entry(&default.entry).is_none()
        {
            return Err(user_error!(
                "the project holds no copy of '{}', the default function of '{}'",
                default.entry,
                slot.label(Dimension::Two)
            )
            .fix("wire a function into it, or place it from the library again"));
        }
        if leaf.slot_type.is_color_image() || leaf.slot_type.form() == &slots::Form::Value {
            continue;
        }
        return Err(user_error!(
            "nothing is wired into '{}', which reads a {}",
            slot.label(Dimension::Two),
            slot.contract.slot_type()
        )
        .fix("wire a function into it, or pick one for it in the Inspector"));
    }
    Ok(())
}

/// The Table of particles a renderer of `interface` draws: what `implicit` feeds into its Table
/// input, else what is wired into it, when that is a Table.
fn drawn_particles(
    interface: &Interface,
    wired: &BTreeMap<SlotPath, Wire>,
    implicit: Option<&ImplicitInput>,
) -> Option<OutputPin<TypedAtConstruction>> {
    let table_id = &renderer_table_input(interface)?.contract.id;
    let particles = match implicit {
        Some(implicit) if implicit.id == table_id => Some(implicit.producer.clone()),
        Some(_) | None => {
            (wired.get(&SlotPath::of_slot(table_id.clone()))).map(|wire| wire.producer.clone())
        }
    };
    particles.filter(|particles| {
        (particles.pin_type().as_data_slot()).is_some_and(|slot_type| slot_type.is_table())
    })
}

/// The placement of a UiNode of `interface` that `wired` wires into: each generic input bound to
/// the type of what is wired into it whole - an output of a UiNode placed before it, and so
/// already bound, or a default function - or what `implicit` feeds into it.
pub(super) fn placement_of(
    interface: &Interface,
    wired: &BTreeMap<SlotPath, Wire>,
    implicit: Option<&ImplicitInput>,
) -> Result<Placement> {
    let implicit_type = match implicit {
        Some(implicit) => Some((
            implicit.id,
            (implicit.producer.pin_type().slot_type())
                .internal_context("an implicit input fed no slot type")?,
        )),
        None => None,
    };
    interface.placement(None, |input| match &implicit_type {
        Some((id, slot_type)) if *id == input => Some(slot_type.clone()),
        _ => wired_slot_type(wired, input),
    })
}

/// Whether a wire goes into the input `slot` of the UiNode at `index` of `ui_graph`, whole or
/// into one of its members.
pub(super) fn is_wired(ui_graph: &UiGraph, index: UiNodeIndex, slot: &SlotId) -> bool {
    (ui_graph.connections.iter()).any(|wire| wire.to == index && wire.to_input.slot == *slot)
}

impl SceneLowering<'_> {
    /// What the UiNode at `index` placing a scene of `interface` as `placement` says binds it
    /// to: its types, and the scene wired into each of its function inputs - picked, the UiNode
    /// it owns there. A user error where none is.
    fn bound_slots_of(
        &self,
        index: UiNodeIndex,
        interface: &Interface,
        placement: &Placement,
    ) -> Result<BoundSlots> {
        let mut functions = BTreeMap::new();
        for input in &interface.inputs {
            let Some(signature) = input.contract.function_signature() else {
                continue;
            };
            let id = &input.contract.id;
            let wire = (self.ui_graph.connections.iter())
                .find(|wire| wire.to == index && wire.to_input.slot == *id);
            let Some(wire) = wire else {
                let label = input.label(placement.bound_types.dimension());
                return Err(
                    user_error!("no scene is wired into or picked for '{label}'")
                        .fix("wire one into it, or pick one in its dropdown"),
                );
            };
            let function = self
                .wired_function(wire.from, signature, &placement.bound_types)
                .with_context(|| format!("the scene wired into '{id}'"))?;
            functions.insert(id.clone(), function);
        }
        Ok(BoundSlots {
            functions,
            types: placement.bound_types.clone(),
            outputs: OutputsAs::Computed,
        })
    }

    /// The scene of the UiNode at `index`, wired into an input calling it as a function of
    /// `signature` on a placement binding `bound_types`: compiled for the types its signature
    /// binds it to, and the scenes fed to its own function inputs. A user error where it fits
    /// not, or where a wire feeds one of its inputs that is no function input: a scene fed to a
    /// function input reads its arguments from what calls it.
    fn wired_function(
        &self,
        index: UiNodeIndex,
        signature: &FunctionSignature,
        bound_types: &BoundTypes,
    ) -> Result<BoundFunction> {
        let ui_node = self.ui_node(index)?;
        let Some(placed_scene) = ui_node.kind.as_placed_scene() else {
            return Err(user_error!(
                "'{}' places no scene to call as a function",
                ui_node.instance_label
            ));
        };
        if self.scenes.name(placed_scene.scene).is_none() {
            return Err(
                user_error!("the scene of '{}' is gone", ui_node.instance_label)
                    .fix("pick another one in its dropdown"),
            );
        }
        let scene = self.scenes.get(placed_scene.scene)?;
        let interface = scene.interface().ready_or_error()?;
        // TODO(Functions) the inputs of a scene fed to a function input that are none of its
        // parameters as captures: what is wired into them, or set on them.
        let captured = (self.ui_graph.connections.iter()).find(|wire| {
            wire.to == index
                && (interface.input(wire.to_input.slot.as_str()))
                    .is_some_and(|input| input.contract.function_signature().is_none())
        });
        if let Some(captured) = captured {
            return Err(unsupported_error!(
                "'{}' is called as a function, and a wire feeds its input '{}'",
                ui_node.instance_label,
                captured.to_input
            )
            .fix("unwire it: a scene called as a function takes its inputs from what calls it"));
        }
        let (_, types) = signature
            .fit(interface, bound_types)
            .with_context(|| format!("'{}' does not fit it", ui_node.instance_label))?;
        let own = self.bound_slots_of(
            index,
            interface,
            &Placement {
                bound_types: types,
                ..interface.unbound_placement()
            },
        )?;
        BoundFunction::new(interface.clone(), scene.callee_for(&own))
    }

    /// Whether every wire out of the UiNode at `index` goes into an input taking a scene as a
    /// function, and one does.
    fn feeds_only_function_inputs(&self, index: UiNodeIndex) -> Result<bool> {
        let mut wires = (self.ui_graph.connections.iter())
            .filter(|wire| wire.from == index)
            .peekable();
        if wires.peek().is_none() {
            return Ok(false);
        }
        for wire in wires {
            // Only a scene takes one: an Output returning a function has no interface to read.
            let reader = &self.ui_node(wire.to)?.kind;
            if reader.as_placed_scene().is_none() {
                return Ok(false);
            }
            let reader = interface_of(reader, self.scenes)?;
            let takes_a_scene = (reader.input_contract_at(&wire.to_input))
                .is_some_and(|input| input.function_signature().is_some());
            if !takes_a_scene {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
