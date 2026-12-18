use super::{
    InputsFrom, Producer, UiConnection, UiGraph, UiNode, UiNodeIndex, at_node, interface_of,
    node_at,
};
use crate::default_function::{has_no_function_unwired, places_a_function};
use crate::graph_scene::returned_code_type;
use crate::ui_node_kind::{function_of_a_position_2d_accepts, graph_ui_node_pin_id};
use crate::{
    AuthoredSceneKind, FedInput, GRAPH_UI_NODE_PIN, InputDeclaration, NestedUiPlacement,
    OutputDeclaration, Placement, UiNodeKind, VALUE_INPUT, default_function_input, output_feeding,
    own_ui_node_value_key,
};
use compiler::hir_graph::HirGraph;
use compiler::ir::{ValueFunctionType, baked_as_image_data};
use compiler::particles::{carried_shape, shape_member_contract};
use compiler::pin::{IntoOutputPin, OutputPin, OutputPins, PinType, TypedAtConstruction};
use compiler::{BoundFunction, BoundSlots, OutputsAs};
use runtime::AuthoredId;
use runtime::EntryDeclaration;
use runtime::operations::prelude::{DataType, DtyImageSize};
use scene_format::{
    Arrivals, ImplicitInput, PlacingIn, Scene, SceneId, Scenes, Target, Wire, binding_of,
    converted_producer, scaled_render_size, unwired_image_data, wired_slot_type,
};
use slots::{
    Arriving, Binding, BoundTypes, Dimension, InputSlot, InputSlotContract, Interface, LiftedAlpha,
    ReadAsFunction, ResolutionScale, Role, SlotId, SlotPath, UserWires,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

/// One scene's placements being lowered: what placing any of them reads - the scene, where it is,
/// what its Input UiNodes give - and the outputs of those placed so far. One per scene lowered,
/// a pack's own included, so every call it places is sited under its packs.
pub(crate) struct SceneLowering<'a> {
    /// Its UiNodes and their wires; `None` for placements held on no canvas (a Switcher's, a scene
    /// shown whole), each placed by its holder ([`Self::place_off_canvas_reading`]).
    canvas: Option<&'a UiGraph>,
    /// The scene it places them in.
    pub(super) host: HostScene,
    pub(super) scenes: &'a Scenes,
    /// The pack UiNodes inlining it into the scene compiled, the outermost first, which enclose
    /// each of its UiNodes ([`UiNodePath::enclosing`](runtime::UiNodePath::enclosing)); none for the scene compiled itself.
    pub(super) enclosing: Vec<AuthoredId>,
    inputs: InputsFrom,
    /// What each UiNode, and each placement nested in one, placed so far gives, by its id.
    pub(super) producers: HashMap<Producer, PlacedOutputs<'a>>,
    /// The UiNode previewed, placed even where it feeds only inputs calling a scene on each row,
    /// which compile it into their own.
    pub(super) previewed: Option<UiNodeIndex>,
    /// The interface of the scene lowered, where it is derived already: what its Output UiNodes
    /// return, read rather than predicted again.
    pub(super) interface: Option<&'a Interface>,
    index: GraphIndex<'a>,
    /// The render size times the scene's resolution scale, where that is not 1, made by the
    /// first [`Self::lower`]: what its image Outputs, and what the preview shows, are stored at.
    pub(super) scene_render_size: Option<OutputPin<DtyImageSize>>,
}

/// The authored scene placements are placed in: what keys the values their inputs left unwired
/// read, the scale it renders at, and what its kind lets them be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostScene {
    pub(crate) scene: SceneId,
    pub(crate) resolution_scale: ResolutionScale,
    pub(crate) kind: AuthoredSceneKind,
}

/// The wires of a scene's UiNodes, indexed once per lowering: placing each UiNode asks them.
pub(crate) struct GraphIndex<'a> {
    into: HashMap<UiNodeIndex, Vec<&'a UiConnection>>,
    out_of: HashMap<UiNodeIndex, Vec<&'a UiConnection>>,
}

impl<'a> GraphIndex<'a> {
    pub(crate) fn of(ui_graph: &'a UiGraph) -> Self {
        let mut index = Self {
            into: HashMap::new(),
            out_of: HashMap::new(),
        };
        for wire in &ui_graph.connections {
            index.into.entry(wire.to).or_default().push(wire);
            index.out_of.entry(wire.from).or_default().push(wire);
        }
        index
    }

    /// No wire at all: placements held on no canvas.
    fn empty() -> Self {
        Self {
            into: HashMap::new(),
            out_of: HashMap::new(),
        }
    }

    /// The wires out of the UiNode at `index`.
    pub(crate) fn out_of(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.out_of.get(&index).map_or(&[], Vec::as_slice)
    }
}

/// What a UiNode, or a placement nested in one, placed gives.
pub(super) struct PlacedOutputs<'a> {
    pub(super) outputs: OutputPins,
    /// What a reader of a function may read it as, in place of its value: a function of some of
    /// its inputs. `None` for a UiNode placing no scene.
    pub(super) passable: Option<PassablePlacement<'a>>,
    /// The functions of its inputs built so far, by the arguments they take: each built once,
    /// however many readers read it.
    pub(super) functions: BTreeMap<Vec<SlotId>, OutputPin<TypedAtConstruction>>,
}

impl PlacedOutputs<'_> {
    fn outputs(outputs: OutputPins) -> Self {
        Self {
            outputs,
            passable: None,
            functions: BTreeMap::new(),
        }
    }
}

/// A placement placed, as what a reader may read it as: a function of some of its inputs
/// ([`SceneLowering::read_feed`]).
pub(super) struct PassablePlacement<'a> {
    pub(super) placement: &'a Placement,
    scene: Cow<'a, Scene>,
    pub(super) interface: Arc<Interface>,
    split: Option<&'a BTreeSet<SlotPath>>,
    /// Every wire into it, what is nested in it included.
    wired: BTreeMap<SlotPath, Wire>,
    /// What the user wired into its inputs, which alone decides whether it can be passed as a
    /// function: what is nested in it fills an input only for what reads its value, while a
    /// reader of it as a function takes that input as an argument.
    pub(super) user_wires: UserWires,
    bound: BoundSlots,
}

impl PassablePlacement<'_> {
    /// Its scene into `graph` as `function`, placed at `at`: its inputs other than the
    /// function's arguments wired as it wires them.
    pub(super) fn place_as_function(
        &self,
        graph: &mut HirGraph,
        at: &PlacingIn,
        function: &ReadAsFunction,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let arrivals = Arrivals {
            wired: &self.wired,
            split: self.split,
            implicit: None,
            bound: &self.bound,
        };
        (self.placement).place_as_function(graph, &self.scene, at, arrivals, function)
    }
}

/// A placement to place: a UiNode's, on the canvas, or one nested in an input of another's.
#[derive(Clone, Copy)]
pub(super) struct ToPlace<'a> {
    pub(super) placement: &'a Placement,
    /// The UiNode placing it, which wires go into; `None` for a nested placement, which none do.
    pub(super) ui_node: Option<UiNodeIndex>,
    /// The inputs its UiNode splits; `None` for a nested placement, which no wire goes into.
    split: Option<&'a BTreeSet<SlotPath>>,
}

impl<'a> ToPlace<'a> {
    /// `placement`, held by no UiNode: nested in an input, or held outside any canvas.
    fn nested(placement: &'a Placement) -> Self {
        Self {
            placement,
            ui_node: None,
            split: None,
        }
    }

    /// The placement of `ui_node`, the UiNode at `index`.
    fn of_ui_node(placement: &'a Placement, index: UiNodeIndex, ui_node: &'a UiNode) -> Self {
        Self {
            placement,
            ui_node: Some(index),
            split: Some(&ui_node.split_inputs),
        }
    }
}

impl<'a> SceneLowering<'a> {
    /// `ui_graph`, a scene of `kind` inlined by the pack UiNodes `enclosing` (none for the scene
    /// compiled), its UiNodes placing the scenes of `scenes` and its Input UiNodes giving what
    /// `inputs` says, none of them placed yet.
    pub(crate) fn new(
        ui_graph: &'a UiGraph,
        scenes: &'a Scenes,
        kind: AuthoredSceneKind,
        enclosing: Vec<AuthoredId>,
        inputs: InputsFrom,
    ) -> Self {
        let host = HostScene {
            scene: ui_graph.scene,
            resolution_scale: ui_graph.resolution_scale,
            kind,
        };
        Self::of(Some(ui_graph), host, scenes, enclosing, inputs)
    }

    /// Placements of `host`, of the scenes of `scenes`, held on no canvas: each placed by its
    /// holder ([`Self::place_off_canvas_reading`]).
    pub(crate) fn held_in(host: HostScene, scenes: &'a Scenes) -> Self {
        Self::of(None, host, scenes, Vec::new(), InputsFrom::Defaults)
    }

    fn of(
        canvas: Option<&'a UiGraph>,
        host: HostScene,
        scenes: &'a Scenes,
        enclosing: Vec<AuthoredId>,
        inputs: InputsFrom,
    ) -> Self {
        Self {
            canvas,
            host,
            scenes,
            enclosing,
            inputs,
            producers: HashMap::new(),
            previewed: None,
            interface: None,
            index: canvas.map_or_else(GraphIndex::empty, GraphIndex::of),
            scene_render_size: None,
        }
    }

    /// Its UiNodes and their wires: an internal error for placements held on no canvas.
    fn canvas(&self) -> Result<&'a UiGraph> {
        (self.canvas).internal_context("reading a UiNode among placements held on no canvas")
    }

    /// The wires into the UiNode at `index`.
    pub(super) fn connections_into(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.index.into.get(&index).map_or(&[], Vec::as_slice)
    }

    /// The wires out of the UiNode at `index`.
    pub(super) fn connections_out_of(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.index.out_of(index)
    }

    /// The UiNodes `wanted` depend on into `graph`, producers first: their warnings, each
    /// naming its UiNode.
    pub(super) fn lower(
        &mut self,
        graph: &mut HirGraph,
        wanted: &[UiNodeIndex],
    ) -> Result<Vec<Error>> {
        if self.scene_render_size.is_none() {
            self.scene_render_size = scaled_render_size(graph, self.host.resolution_scale);
        }
        let ui_graph = self.canvas()?;
        // Dependency-first, so a UiNode's producers already have an address by the time it is
        // added: a `HirGraph` child may only reference earlier children.
        let order = super::upstream_of(ui_graph, wanted)?;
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
        let id = Producer::UiNode(self.ui_node(index).ok()?.id());
        Some(&self.producers.get(&id)?.outputs)
    }

    pub(super) fn ui_node(&self, index: UiNodeIndex) -> Result<&'a UiNode> {
        node_at(self.canvas()?, index)
    }

    /// The interface of the UiNode at `index`, read to know what it reads of a wire into it;
    /// `None` where it cannot be read, its own error, reported where it is built, never that of
    /// what is wired into it.
    pub(super) fn readable_interface(
        &self,
        index: UiNodeIndex,
    ) -> Result<Option<Cow<'a, Interface>>> {
        Ok(interface_of(&self.ui_node(index)?.kind, self.scenes).ok())
    }

    /// One UiNode into the graph, its outputs recorded: its warnings. One fed only to inputs
    /// calling a scene on each row is compiled into the scene calling it, never placed - unless it
    /// is previewed.
    fn place_ui_node(&mut self, graph: &mut HirGraph, index: UiNodeIndex) -> Result<Vec<Error>> {
        if self.previewed != Some(index) && self.feeds_only_inputs_calling_it(index)? {
            return Ok(Vec::new());
        }
        let ui_node = self.ui_node(index)?;
        let (placed, warnings) = match &ui_node.kind {
            // A particle scene lowers them itself (`particles/lowering.rs`).
            UiNodeKind::Placement(scene_format::ScenePlacement {
                placed: scene_format::Placed::Rule(_),
                ..
            })
            | UiNodeKind::TableOfParticles(_) => {
                return Err(user_error!("it belongs in a particle scene only")
                    .fix("delete it, or move it into a particle scene"));
            }
            UiNodeKind::Placement { .. } => self.place_scene(graph, index, None)?,
            UiNodeKind::Input(input) => {
                let (producer, warnings) = match &self.inputs {
                    InputsFrom::Parameters(parameters) => {
                        let parameter = parameters.get(&input.id).cloned();
                        let parameter = parameter.with_internal_context(|| {
                            format!("the input '{}' has no parameter", input.id)
                        })?;
                        (parameter, Vec::new())
                    }
                    InputsFrom::Defaults => self.input_default(graph, index, input)?,
                };
                (
                    PlacedOutputs::outputs(OutputPins::new(vec![(
                        GRAPH_UI_NODE_PIN.to_owned(),
                        producer,
                    )])),
                    warnings,
                )
            }
            // The graph's parameter playing it: what its caller passes, or for
            // the graph shown on its own, its driver.
            UiNodeKind::InheritedInput(input) => (
                PlacedOutputs::outputs(OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    graph.role_parameter(&input.role),
                )])),
                Vec::new(),
            ),
            UiNodeKind::Value(value) => (
                PlacedOutputs::outputs(OutputPins::new(vec![(
                    GRAPH_UI_NODE_PIN.to_owned(),
                    self.read_own_value_slot(graph, index, &value.label)?,
                )])),
                Vec::new(),
            ),
            UiNodeKind::Output(output) => {
                let (outputs, warnings) = self.place_output(graph, index, output)?;
                (PlacedOutputs::outputs(outputs), warnings)
            }
        };
        self.producers
            .insert(Producer::UiNode(ui_node.id()), placed);
        Ok(warnings)
    }

    /// What the Input UiNode at `index`, declaring `input`, gives with nothing to feed it, its graph
    /// shown on its own: a function of a `Position2D` the function standing in for its graph's
    /// input ([`crate::default_function_input`]) - else, where its project holds none, the transparent
    /// ImageData; a value the default set on it ([`Self::read_own_value_slot`]). With the warnings
    /// of the function.
    fn input_default(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        input: &InputDeclaration,
    ) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
        if !input.slot_type.is_function_of_a_position_2d() {
            let value = self.read_own_value_slot(graph, index, &input.label)?;
            return Ok((value, Vec::new()));
        }
        let input = default_function_input();
        let Some(function) = self.ui_node(index)?.nested().get(&input) else {
            return Ok((unwired_image_data(graph).into_output_pin(), Vec::new()));
        };
        let warnings = self.place_nested(graph, function, &input, None)?;
        let from = Producer::Placement(function.placement.id);
        let own = interface_of(&self.ui_node(index)?.kind, self.scenes)?;
        let slot = (own.input(input.as_str()))
            .internal_context("an Input of an image has an input for its default function")?;
        let output = self.nested_output(function, FedInput::Slot { slot, holder: &own })?;
        let producer = self.read_feed(graph, from, &output, None, &SlotPath::of_slot(input))?;
        Ok((producer, warnings))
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
        let declaration = EntryDeclaration::of_slot(slot, label.to_owned())?;
        graph.stored_read(
            own_ui_node_value_key(self.host.scene, ui_node.id()),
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
        let wired: BTreeSet<&SlotId> = (self.connections_into(index).iter())
            .map(|wire| &wire.to_input.slot)
            .collect();
        interface.binding(None, |id| {
            let contract = &interface.input(id.as_str())?.contract;
            // Whether it refuses a wire depends on no encoding.
            wired
                .contains(id)
                .then(|| Arriving::encoding_unknown(contract.slot_type()))
        })?;
        Ok(())
    }

    /// What the Output UiNode at `index`, declaring `output`, gives: what is
    /// wired into it, plugged as a wire into an input of its type is. A user
    /// error when nothing is.
    fn place_output(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        output: &OutputDeclaration,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let returned = match self.interface {
            Some(interface) => returned_function(interface, &output.id),
            None => returned_code_type(self.canvas()?, self.scenes, index, output)?,
        };
        // An Output returning a function reads none: its own pin is of a single value, which some
        // ValueTypes have no storage for.
        let interface = match returned {
            Some(_) => None,
            None => Some(interface_of(&self.ui_node(index)?.kind, self.scenes)?),
        };
        let (wired, _) = self.feeds_into(graph, index, interface.as_deref())?;
        let path = SlotPath::of_slot(graph_ui_node_pin_id());
        let Some(wire) = wired.get(&path) else {
            return Err(
                user_error!("nothing is wired into the output '{}'", output.label)
                    .fix("wire what the scene gives into it, or delete it"),
            );
        };
        let Some(interface) = interface else {
            let returned = returned.internal_context("no function returned")?;
            // Its interface predicted the encoding the code wired computes in, which its callers
            // compose it in; what it is a function of depends on the arguments its graph is
            // passed as a function of, which its interface does not know.
            let wired_type = wire.producer.pin_type();
            let computes_it = matches!(
                &wired_type,
                PinType::ValueFunction(wired) if wired.encoding == returned.encoding
            );
            if !computes_it {
                return Err(internal_error!(
                    "returning a {wired_type} from the output '{}', which returns a {}",
                    output.label,
                    returned.pin_type()
                ));
            }
            let outputs = vec![(GRAPH_UI_NODE_PIN.to_owned(), wire.producer.clone())];
            return Ok((OutputPins::new(outputs), Vec::new()));
        };
        let accepts = match output.slot_type.as_leaf() {
            Some(leaf) if leaf.is_function_of_a_position_2d() => {
                Some(function_of_a_position_2d_accepts(leaf)?)
            }
            _ => None,
        };
        // An image Output's pin is generic over colour (`OutputDeclaration::shown_value_type`):
        // bound to the colour ValueType wired into it, which it gives as it is. Wired what it does
        // not take, it reads its declared type, which the wire converts into or refuses.
        let wired_type = wire.producer.pin_type().slot_type();
        let bound = (interface.bind(None, |_| wired_type.clone().map(Arriving::encoding_unknown)))
            .ok()
            .and_then(|bound_types| bound_types.type_of(&graph_ui_node_pin_id()).cloned())
            .unwrap_or_else(|| output.slot_type.clone());
        let target = Target {
            pin_type: DataType::Slot(bound).into(),
            contract: interface.input_contract_at(&path),
            // An Output's pin is of the type it declares, following no dimension.
            dimension: Dimension::default(),
            accepts,
            // An Output UiNode requires no storage: it bakes at the render size.
            size_inputs: &[],
            // No code reads what it gives out: nothing to read straight.
            lifted_alpha: LiftedAlpha::Removed,
        };
        let (mut producer, _, warning) = converted_producer(graph, wire, &target, &path)?;
        // A ValueFunction wired into an image Output that returns no code - something requires
        // storing it (`returned_code_type`) - is given as the image it is baked into at the
        // render size times the scene's resolution scale (`insert_bakes`), as an input requiring
        // stored data bakes it (a shape drawn, as a colour).
        if output.slot_type.is_function_of_a_position_2d() {
            let declared = DataType::Slot(output.slot_type.clone());
            producer = baked_as_image_data(graph, producer, &declared, self.scene_render_size)?;
        }
        Ok((
            OutputPins::new(vec![(GRAPH_UI_NODE_PIN.to_owned(), producer)]),
            warning.into_iter().collect(),
        ))
    }

    /// The scene UiNode at `index` into the graph, fed by `implicit`
    /// ([`Self::place_placement`]): what it gives, and its scene's interface warnings.
    pub(super) fn place_scene(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        implicit: Option<ImplicitInput>,
    ) -> Result<(PlacedOutputs<'a>, Vec<Error>)> {
        let ui_node = self.ui_node(index)?;
        let placement =
            (ui_node.placement()).internal_context("placing a node placing no scene")?;
        let to_place = ToPlace::of_ui_node(placement, index, ui_node);
        self.place_placement(graph, to_place, implicit, None, BTreeMap::new())
    }

    /// The placement `to_place` into the graph, its inputs wired as [`Self::arrivals_of`] says,
    /// fed by `implicit` or filled in, its call sited at its path: what it gives, and its scene's
    /// interface warnings.
    fn place_placement(
        &mut self,
        graph: &mut HirGraph,
        to_place: ToPlace<'a>,
        implicit: Option<ImplicitInput>,
        particles: Option<&OutputPin<TypedAtConstruction>>,
        passed: BTreeMap<SlotPath, Wire>,
    ) -> Result<(PlacedOutputs<'a>, Vec<Error>)> {
        let placement = to_place.placement;
        let scene = placement.scene(self.scenes)?;
        let interface = Arc::clone(scene.interface().ready_or_error()?);
        let WhatArrives {
            wired,
            not_by_user,
            bound,
            mut warnings,
        } = self.arrivals_of(
            graph,
            to_place,
            (&scene, &interface),
            implicit.as_ref(),
            particles,
            passed,
        )?;
        let arrivals = Arrivals {
            wired: &wired,
            split: to_place.split,
            implicit,
            bound: &bound,
        };
        let at = placing_in(self.host, &self.enclosing, self.scene_render_size);
        let (outputs, placing_warnings) = placement.place(graph, &scene, &at, arrivals)?;
        warnings.extend(placing_warnings);
        let user_wires = UserWires::new((interface.inputs.iter()).filter_map(|input| {
            let id = &input.contract.id;
            if not_by_user.contains(&SlotPath::of_slot(id.clone())) {
                return None;
            }
            Some((id.clone(), wired_slot_type(&wired, id)?))
        }));
        let passable = PassablePlacement {
            placement,
            scene,
            interface,
            split: to_place.split,
            wired,
            user_wires,
            bound,
        };
        let placed = PlacedOutputs {
            outputs,
            passable: Some(passable),
            functions: BTreeMap::new(),
        };
        Ok((placed, warnings))
    }

    /// What arrives at the inputs of `to_place`, placing `scene` of `interface`: the wires of the
    /// canvas, or what its holder `passed` it, then the placements nested in it, placed first,
    /// drawing the particles it draws, else `particles`, and the shape of those particles; which
    /// of them the user wired none of; what that binds it to; and the warnings of what is nested,
    /// and of the scenes its wires are routed through. `implicit` is fed into it, and read to bind
    /// it.
    fn arrivals_of(
        &mut self,
        graph: &mut HirGraph,
        to_place: ToPlace<'a>,
        (scene, interface): (&Scene, &Interface),
        implicit: Option<&ImplicitInput>,
        particles: Option<&OutputPin<TypedAtConstruction>>,
        passed: BTreeMap<SlotPath, Wire>,
    ) -> Result<WhatArrives> {
        let placement = to_place.placement;
        // The wires of the UiNodes of the canvas first: a renderer's Table of particles is one,
        // which what is nested in it reads the shape of.
        let (mut wired, mut warnings) = match to_place.ui_node {
            Some(index) => self.canvas_feeds_into(graph, index, Some(interface))?,
            None => (passed, Vec::new()),
        };
        let particles = drawn_particles(interface, &wired, implicit).or_else(|| particles.cloned());
        let (nested, nested_warnings) =
            self.nested_feeds(graph, placement, Some(interface), particles.as_ref())?;
        warnings.extend(nested_warnings);
        let mut not_by_user: BTreeSet<SlotPath> = nested.keys().cloned().collect();
        wired.extend(nested);
        if let Some(particles) = &particles {
            let unset = |id: &SlotId| {
                !placement.values_set_by_owner.contains_key(id)
                    && !wired.contains_key(&SlotPath::of_slot(id.clone()))
            };
            let shapes = particle_shapes(graph, interface, particles, unset)?;
            not_by_user.extend(shapes.keys().cloned());
            wired.extend(shapes);
        }
        // A renderer draws its particle scene's particles while nothing is wired into it - here,
        // in a graph, it draws nothing.
        let draws_nothing = self.host.kind == AuthoredSceneKind::Graph
            && interface
                .rendered_table_input()
                .is_some_and(|table| !(wired.keys()).any(|path| path.slot == table.contract.id));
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
        let binding = binding_of(interface, &wired, implicit);
        // An input with nothing to read says so before a binding refusing it does.
        let dimension = (binding.as_ref()).map_or(Dimension::default(), |binding| {
            binding.bound_types.dimension()
        });
        verify_functions_wired((interface, scene), &wired, dimension)
            .map_err(pointing_to_a_particle_scene)?;
        let binding = binding.map_err(pointing_to_a_particle_scene)?;
        let bound = self.bound_slots_of(to_place, interface, &binding)?;
        Ok(WhatArrives {
            wired,
            not_by_user,
            bound,
            warnings,
        })
    }

    /// What the placements nested in `placement`, of `interface` - `None` where it cannot be read
    /// -, feed its inputs, each placed first, drawing `particles`: what it reads of each, by its
    /// input, and their warnings. One nested in an input calling a scene on each row is compiled
    /// into its reader's ([`Self::bound_slots_of`]), never placed.
    pub(super) fn nested_feeds(
        &mut self,
        graph: &mut HirGraph,
        placement: &'a Placement,
        interface: Option<&Interface>,
        particles: Option<&OutputPin<TypedAtConstruction>>,
    ) -> Result<(BTreeMap<SlotPath, Wire>, Vec<Error>)> {
        let mut wired = BTreeMap::new();
        let mut warnings = Vec::new();
        for (input, nested) in &placement.nested {
            let into = SlotPath::of_slot(input.clone());
            let reads = interface.and_then(|interface| interface.input_contract_at(&into));
            if reads.is_some_and(InputSlotContract::is_called_on_rows) {
                continue;
            }
            // An input its holder no longer declares has nothing to feed.
            let Some(fed) = interface.and_then(|holder| {
                let slot = holder.input(input.as_str())?;
                Some(FedInput::Slot { slot, holder })
            }) else {
                continue;
            };
            warnings.extend(self.place_nested(graph, nested, input, particles)?);
            let from = Producer::Placement(nested.placement.id);
            let output = self.nested_output(nested, fed)?;
            let producer = self.read_feed(graph, from, &output, reads, &into)?;
            let output_contract = (self.producers.get(&from))
                .and_then(|placed| placed.passable.as_ref())
                .and_then(|passable| passable.interface.output_contract_at(&output).cloned());
            wired.insert(into, Wire::new(producer, output_contract, None));
        }
        Ok((wired, warnings))
    }

    /// The placement nested as `nested` in the input `input` into the graph, drawing
    /// `particles`: its warnings, each naming it.
    fn place_nested(
        &mut self,
        graph: &mut HirGraph,
        nested: &'a NestedUiPlacement,
        input: &SlotId,
        particles: Option<&OutputPin<TypedAtConstruction>>,
    ) -> Result<Vec<Error>> {
        let label = &nested.placement.label;
        let id = nested.placement.id;
        let located =
            |error: Error| (error.context(format!("the node '{label}'"))).attach(id.as_authored());
        let to_place = ToPlace::nested(&nested.placement);
        let (placed, warnings) =
            (self.place_placement(graph, to_place, None, particles, BTreeMap::new()))
                .with_context(|| {
                    format!("placing '{label}', the function of its input '{input}'")
                })?;
        self.producers.insert(Producer::Placement(id), placed);
        Ok(warnings.into_iter().map(located).collect())
    }

    /// The output of `nested`, placed already, feeding `into` ([`output_feeding`]).
    fn nested_output(&self, nested: &NestedUiPlacement, into: FedInput) -> Result<SlotPath> {
        let placement = &nested.placement;
        let interface = (self.producers.get(&Producer::Placement(placement.id)))
            .and_then(|placed| placed.passable.as_ref())
            .map(|passable| &passable.interface)
            .with_internal_context(|| format!("'{}' is not placed yet", placement.label))?;
        let chosen = nested.chosen_output.as_ref();
        let output = output_feeding(into, &placement.label, interface, chosen)
            .map_err(|error| located_on(placement, error))?;
        Ok(SlotPath::of_slot(output.contract.id.clone()))
    }

    /// The placement `placement`, held on no canvas (a Switcher's clip, what one of its layers
    /// nests, a scene shown whole), into the graph, fed `passed` by its holder: what its output
    /// `output` gives, read as what feeds `into`, and its warnings, each naming it.
    pub(crate) fn place_off_canvas_reading(
        &mut self,
        graph: &mut HirGraph,
        placement: &'a Placement,
        (output, into): (&SlotPath, &SlotPath),
        passed: BTreeMap<SlotPath, Wire>,
    ) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
        let (_, warnings) = self.place_off_canvas(graph, placement, None, passed)?;
        let id = placement.id;
        let producer = (self.read_feed(graph, Producer::Placement(id), output, None, into))
            .map_err(|error| located_on(placement, error))?;
        Ok((producer, warnings))
    }

    /// The placement `placement`, held on no canvas and in no input - a Switcher's clip, a wire's
    /// bridge step, a particle scene's renderer -, into the graph, fed `implicit` and `passed` by
    /// its holder, what it gives recorded as its own: its outputs, and its warnings, each naming
    /// it.
    pub(super) fn place_off_canvas(
        &mut self,
        graph: &mut HirGraph,
        placement: &'a Placement,
        implicit: Option<ImplicitInput>,
        passed: BTreeMap<SlotPath, Wire>,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let to_place = ToPlace::nested(placement);
        let (placed, warnings) = (self.place_placement(graph, to_place, implicit, None, passed))
            .map_err(|error| located_on(placement, error.context("placing it")))?;
        let outputs = placed.outputs.clone();
        self.producers
            .insert(Producer::Placement(placement.id), placed);
        let warnings = (warnings.into_iter())
            .map(|warning| located_on(placement, warning))
            .collect();
        Ok((outputs, warnings))
    }
}

/// `error`, which placing `placement` held apart met, naming it and pointing at it.
fn located_on(placement: &Placement, error: Error) -> Error {
    (error.context(format!("'{}'", placement.label))).attach(placement.id.as_authored())
}

/// Where a placement of `host` is placed: in it, inlined by the packs `enclosing` it, at
/// `render_size` where that is not the graph's, and at its scale.
pub(super) fn placing_in(
    host: HostScene,
    enclosing: &[AuthoredId],
    render_size: Option<OutputPin<DtyImageSize>>,
) -> PlacingIn<'_> {
    PlacingIn {
        host_scene: host.scene,
        enclosing,
        render_size,
        host_scale: host.resolution_scale,
    }
}

/// The function the output `id` of `interface` returns, where its graph returns one as code
/// ([`returned_code_type`]).
fn returned_function(interface: &Interface, id: &SlotId) -> Option<ValueFunctionType> {
    let output = (interface.outputs.iter()).find(|output| output.contract.id == *id)?;
    let leaf = output.contract.leaf()?;
    Some(ValueFunctionType {
        encoding: leaf.code_encoding?,
        form: leaf.slot_type.form().clone(),
    })
}

/// A wire into each input of `interface` playing `particle_shape` that `unset` says nothing
/// sets, from the shape `particles` carry; none where they carry none.
fn particle_shapes(
    graph: &mut HirGraph,
    interface: &Interface,
    particles: &OutputPin<TypedAtConstruction>,
    unset: impl Fn(&SlotId) -> bool,
) -> Result<BTreeMap<SlotPath, Wire>> {
    let reading: Vec<&SlotId> = (interface.inputs.iter())
        .filter(|input| {
            input.contract.role == Some(Role::ParticleShape) && unset(&input.contract.id)
        })
        .map(|input| &input.contract.id)
        .collect();
    if reading.is_empty() {
        return Ok(BTreeMap::new());
    }
    let Some(shape) = carried_shape(graph, particles) else {
        return Ok(BTreeMap::new());
    };
    let wire = Wire::of_default(shape?, Some(shape_member_contract()?));
    Ok((reading.into_iter())
        .map(|id| (SlotPath::of_slot(id.clone()), wire.clone()))
        .collect())
}

/// A user error where an input of `interface`, `scene`'s, placed in `dimension`, that `wired` -
/// its default functions placed included - wires nothing into has no function to read
/// ([`has_no_function_unwired`]). Also, whatever its type, one whose default function the project
/// holds no copy of.
pub(super) fn verify_functions_wired(
    (interface, scene): (&Interface, &Scene),
    wired: &BTreeMap<SlotPath, Wire>,
    dimension: Dimension,
) -> Result<()> {
    let placing_a_function = |slot: &&InputSlot| places_a_function(slot, dimension);
    for slot in (interface.inputs.iter()).filter(placing_a_function) {
        let path = SlotPath::of_slot(slot.contract.id.clone());
        if wired.keys().any(|wired| wired.is_at_or_within(&path)) {
            continue;
        }
        if let Some(default) = &slot.default_function
            && scene.owned_entry_copy(&default.entry).is_none()
        {
            return Err(user_error!(
                "the project holds no copy of '{}', the default function of '{}'",
                default.entry,
                slot.label(dimension)
            )
            .fix("wire a function into it, or place it from the library again"));
        }
        if !has_no_function_unwired(slot, dimension) {
            continue;
        }
        return Err(user_error!(
            "nothing is wired into '{}', which reads a {}",
            slot.label(dimension),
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
    let table_id = &interface.rendered_table_input()?.contract.id;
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

/// Whether a wire goes into the input `slot` of the UiNode at `index` of `ui_graph`, whole or
/// into one of its members.
pub(super) fn is_wired(ui_graph: &UiGraph, index: UiNodeIndex, slot: &SlotId) -> bool {
    (ui_graph.connections.iter()).any(|wire| wire.to == index && wire.to_input.slot == *slot)
}

impl<'a> SceneLowering<'a> {
    /// What the placement `to_place` of a scene of `interface` as `binding` says binds it to: its
    /// types, and the scene fed to each of its inputs calling one on each row - wired, or nested
    /// there. A user error where none is.
    fn bound_slots_of(
        &self,
        to_place: ToPlace<'a>,
        interface: &Interface,
        binding: &Binding,
    ) -> Result<BoundSlots> {
        let mut functions = BTreeMap::new();
        for input in interface.inputs_called_on_rows() {
            let id = &input.contract.id;
            let wire = (to_place.ui_node.into_iter())
                .flat_map(|index| self.connections_into(index))
                .find(|wire| wire.to_input.slot == *id);
            let called = match (wire, to_place.placement.nested.get(id)) {
                (Some(wire), _) => self.to_place_at(wire.from)?,
                (None, Some(nested)) => ToPlace::nested(&nested.placement),
                (None, None) => {
                    let label = input.label(binding.bound_types.dimension());
                    return Err(
                        user_error!("no scene is wired into or picked for '{label}'")
                            .fix("wire one into it, or pick one in its dropdown"),
                    );
                }
            };
            let function = self
                .wired_function(called, &input.contract, &binding.bound_types)
                .with_context(|| format!("the scene wired into '{id}'"))?;
            functions.insert(id.clone(), function);
        }
        Ok(BoundSlots {
            functions,
            types: binding.bound_types.clone(),
            outputs: OutputsAs::Computed,
        })
    }

    /// The placement of the UiNode at `index`, called as a function. A user error where it places
    /// none.
    fn to_place_at(&self, index: UiNodeIndex) -> Result<ToPlace<'a>> {
        let ui_node = self.ui_node(index)?;
        let placement = (ui_node.placement()).filter(|_| ui_node.kind.places_a_scene());
        let Some(placement) = placement else {
            return Err(user_error!(
                "'{}' places no scene to call as a function",
                ui_node.label()
            )
            .fix("wire a node placing a scene into the input instead"));
        };
        Ok(ToPlace::of_ui_node(placement, index, ui_node))
    }

    /// The scene of the placement `to_place`, fed to `input`, calling it on each row, on a placement
    /// binding `bound_types`: the column each of its inputs reads, and its compile at the types it
    /// declares, the scenes fed to its own inputs calling one. A user error where it fits not, or
    /// where a wire, or a placement nested in it, feeds one of its inputs that calls no scene: a
    /// scene called on each row reads its arguments from what calls it.
    fn wired_function(
        &self,
        to_place: ToPlace<'a>,
        input: &InputSlotContract,
        bound_types: &BoundTypes,
    ) -> Result<BoundFunction> {
        let placement = to_place.placement;
        let label = &placement.label;
        if let Some(scene) = placement.placed.placed_entry()
            && self.scenes.name(scene).is_none()
        {
            return Err(user_error!("the scene of '{label}' is gone")
                .fix("pick another one in its dropdown"));
        }
        let scene = placement.scene(self.scenes)?;
        let interface = scene.interface().ready_or_error()?;
        let calls_no_scene = |input: &SlotId| {
            (interface.input(input.as_str()))
                .is_some_and(|input| !input.contract.is_called_on_rows())
        };
        // TODO(Functions) the inputs of a scene called on each row that read no column as
        // captures: what is wired into them, or set on them.
        let captured = (to_place.ui_node.into_iter())
            .flat_map(|index| self.connections_into(index))
            .map(|wire| &wire.to_input.slot)
            .chain(placement.nested.keys())
            .find(|input| calls_no_scene(input));
        if let Some(captured) = captured {
            return Err(unsupported_error!(
                "'{label}' is called as a function, and a wire feeds its input '{captured}'"
            )
            .fix("unwire it: a scene called as a function takes its inputs from what calls it"));
        }
        let rows_read = (input.verify_called_on_rows(interface, bound_types))
            .with_context(|| format!("'{label}' does not fit it"))?
            .with_internal_context(|| {
                format!("'{label}' is called on the rows of a Table its caller does not bind")
            })?;
        // TODO(Functions) bind a generic scene's inputs to the columns they read, which
        // `verify_called_on_rows` refuses until then.
        let own = self.bound_slots_of(to_place, interface, &interface.unbound_binding())?;
        BoundFunction::new(interface.clone(), rows_read, scene.callee_for(&own))
    }

    /// Whether every wire out of the UiNode at `index` goes into an input calling a scene on each
    /// row, and one does.
    fn feeds_only_inputs_calling_it(&self, index: UiNodeIndex) -> Result<bool> {
        let wires = self.connections_out_of(index);
        if wires.is_empty() {
            return Ok(false);
        }
        for wire in wires {
            // Only a scene takes one: an Output returning a function has no interface to read.
            if !self.ui_node(wire.to)?.kind.places_a_scene() {
                return Ok(false);
            }
            let reader = self.readable_interface(wire.to)?;
            let takes_a_scene = (reader.as_deref())
                .and_then(|reader| reader.input_contract_at(&wire.to_input))
                .is_some_and(|input| input.is_called_on_rows());
            if !takes_a_scene {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// What arrives at the inputs of a placement ([`SceneLowering::arrivals_of`]).
struct WhatArrives {
    /// The wires into each input, of the canvas and of what is nested in it.
    wired: BTreeMap<SlotPath, Wire>,
    /// The inputs the user wired none of.
    not_by_user: BTreeSet<SlotPath>,
    /// What those wires bind it to.
    bound: BoundSlots,
    /// The warnings of what is nested, and of the scenes its wires are routed through.
    warnings: Vec<Error>,
}
