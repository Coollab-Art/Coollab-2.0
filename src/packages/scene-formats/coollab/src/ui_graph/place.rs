use super::wiring::{
    NodeWires, Target, Wire, connect_and_plug, converted_producer, unwired_image_data,
    wired_encoding, wired_slot_type,
};
use super::{
    InputsFrom, Owner, UiConnection, UiGraph, UiNode, UiNodeIndex, at_node, interface_of, node_at,
    rendered_table_input,
};
use crate::default_function::{has_no_function_unwired, places_a_function};
use crate::graph_scene::returned_code_type;
use crate::ui_graph::NodeId;
use crate::ui_node_kind::{function_of_a_position_2d_accepts, graph_ui_node_pin_id};
use crate::{
    AuthoredSceneKind, DEFAULT_FUNCTION_INPUT, GRAPH_UI_NODE_PIN, InputDeclaration,
    OutputDeclaration, UiNodeKind, VALUE_INPUT, own_ui_node_value_key,
};
use compiler::hir_graph::HirGraph;
use compiler::image::HirScaledImageSize;
use compiler::ir::{HirConstant, HirStored, ValueFunctionType};
use compiler::particles::{carried_shape, shape_member_contract};
use compiler::pin::{
    InputPinGroup, IntoOutputPin, OutputPin, OutputPins, PinType, TypedAtConstruction,
    baked_data_type,
};
use compiler::{BoundFunction, BoundSlots, OutputsAs};
use runtime::AuthoredId;
use runtime::operations::prelude::{DataType, DtyImageSize};
use runtime::{EntryDeclaration, UiNodePath};
use scene_format::{Scene, Scenes};
use slots::{
    Arriving, Binding, BoundTypes, Dimension, Form, GridShape, InheritedRole, InputSlot,
    InputSlotContract, Interface, LiftedAlpha, PassableScene, ReadAsFunction, Refusal,
    ResolutionScale, Role, SlotId, SlotPath, SlotType, UsersWires,
};
use std::borrow::Cow;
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
    enclosing: Vec<AuthoredId>,
    inputs: InputsFrom,
    producers: HashMap<UiNodeIndex, Placed>,
    /// The UiNode previewed, placed even where it feeds only inputs calling a scene on each row,
    /// which compile it into their own.
    pub(super) previewed: Option<UiNodeIndex>,
    /// The interface of the scene lowered, where it is derived already: what its Output UiNodes
    /// return, read rather than predicted again.
    pub(super) interface: Option<&'a Interface>,
    /// The owners whose owned UiNodes are being placed, the outermost first: an owner owned,
    /// through its own, by an owned UiNode it is placing is refused.
    placing_owned_of: Vec<UiNodeIndex>,
    index: GraphIndex<'a>,
    /// The render size times the scene's resolution scale, where that is not 1, made by the
    /// first [`Self::lower`]: what its image Outputs, and what the preview shows, are stored at.
    pub(super) scene_render_size: Option<OutputPin<DtyImageSize>>,
}

/// The wires of a scene's UiNodes, and what each UiNode owns, indexed once per lowering: placing
/// each UiNode asks them.
pub(crate) struct GraphIndex<'a> {
    into: HashMap<UiNodeIndex, Vec<&'a UiConnection>>,
    out_of: HashMap<UiNodeIndex, Vec<&'a UiConnection>>,
    /// The UiNodes each UiNode owns ([`UiNode::owner`]), with the input each feeds.
    owned_by: HashMap<NodeId, Vec<(UiNodeIndex, &'a SlotId)>>,
}

impl<'a> GraphIndex<'a> {
    pub(crate) fn of(ui_graph: &'a UiGraph) -> Self {
        let mut index = Self {
            into: HashMap::new(),
            out_of: HashMap::new(),
            owned_by: HashMap::new(),
        };
        for wire in &ui_graph.connections {
            index.into.entry(wire.to).or_default().push(wire);
            index.out_of.entry(wire.from).or_default().push(wire);
        }
        for (at, node) in ui_graph.nodes.iter().enumerate() {
            if let Some((owner, input)) = node.owner.as_ref().and_then(Owner::fed) {
                let owned = index.owned_by.entry(owner).or_default();
                owned.push((UiNodeIndex(at), input));
            }
        }
        index
    }

    /// The wires out of the UiNode at `index`.
    pub(crate) fn out_of(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.out_of.get(&index).map_or(&[], Vec::as_slice)
    }
}

/// What a UiNode placed gives.
pub(super) struct Placed {
    pub(super) outputs: OutputPins,
    /// What each wire out of it whole into a reader of a function reads in place of its value, by
    /// the UiNode and the input it goes into: the function of the inputs taking the reader's
    /// parameters (`slots::Interface::read_as_function_by`), or why it cannot be passed as one.
    pub(super) read_as_function: FunctionsByWire,
}

/// [`Placed::read_as_function`].
pub(super) type FunctionsByWire =
    HashMap<(UiNodeIndex, SlotPath), std::result::Result<OutputPin<TypedAtConstruction>, Refusal>>;

impl Placed {
    fn outputs(outputs: OutputPins) -> Self {
        Self {
            outputs,
            read_as_function: HashMap::new(),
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
        enclosing: Vec<AuthoredId>,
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
            interface: None,
            placing_owned_of: Vec::new(),
            index: GraphIndex::of(ui_graph),
            scene_render_size: None,
        }
    }

    /// The wires into the UiNode at `index`.
    pub(super) fn connections_into(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.index.into.get(&index).map_or(&[], Vec::as_slice)
    }

    /// The wires out of the UiNode at `index`.
    pub(super) fn connections_out_of(&self, index: UiNodeIndex) -> &[&'a UiConnection] {
        self.index.out_of(index)
    }

    /// Whether a wire goes into the input `slot` of the UiNode at `index`, whole or into one of
    /// its members.
    fn is_wired(&self, index: UiNodeIndex, slot: &SlotId) -> bool {
        (self.connections_into(index).iter()).any(|wire| wire.to_input.slot == *slot)
    }

    /// The UiNodes `wanted` depend on into `graph`, producers first: their warnings, each
    /// naming its UiNode.
    pub(super) fn lower(
        &mut self,
        graph: &mut HirGraph,
        wanted: &[UiNodeIndex],
    ) -> Result<Vec<Error>> {
        if self.scene_render_size.is_none() {
            self.scene_render_size = scaled_render_size(graph, self.ui_graph.resolution_scale);
        }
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

    /// The scene `ui_node` places: its project's, or the one a Math Expression or Audio Levels
    /// makes. An error for a UiNode placing none.
    pub(super) fn scene_placed_by(&self, ui_node: &UiNode) -> Result<Cow<'a, Scene>> {
        match &ui_node.kind {
            UiNodeKind::Scene(placed) => Ok(Cow::Borrowed(self.scenes.get(placed.scene)?)),
            UiNodeKind::Expression(expression) => Ok(Cow::Owned(expression.scene()?)),
            UiNodeKind::AudioLevels(bands) => Ok(Cow::Owned(bands.scene()?)),
            _ => Err(internal_error!(
                "'{}' places no scene",
                ui_node.instance_label
            )),
        }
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

    /// One UiNode into the graph, its outputs recorded, its role inputs inheriting what
    /// `inherited` says: its warnings. One fed only to inputs calling a scene on each row is
    /// compiled into the scene calling it, never placed - unless it is previewed.
    fn place_ui_node(
        &mut self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        inherited: Option<&Inherited>,
    ) -> Result<Vec<Error>> {
        if self.previewed != Some(index) && self.feeds_only_inputs_calling_it(index)? {
            return Ok(Vec::new());
        }
        let ui_node = self.ui_node(index)?;
        let (placed, warnings) = match &ui_node.kind {
            UiNodeKind::Scene(_) | UiNodeKind::Expression(_) | UiNodeKind::AudioLevels(_) => {
                self.place_scene(graph, index, None, inherited)?
            }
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
                    Placed::outputs(OutputPins::new(vec![(
                        GRAPH_UI_NODE_PIN.to_owned(),
                        producer,
                    )])),
                    warnings,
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

    /// What the Input UiNode at `index`, declaring `input`, gives with nothing to feed it, its graph
    /// shown on its own: a function of a `Position2D` the function it owns for its input
    /// [`DEFAULT_FUNCTION_INPUT`] - the one standing in for its graph's input - else, where its
    /// project holds none, the transparent ImageData; a value the default set on it
    /// ([`Self::read_own_value_slot`]). With the warnings of what it owns.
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
        let ui_node = self.ui_node(index)?;
        let owned = (self.index.owned_by.get(&ui_node.id).cloned()).unwrap_or_default();
        let is_owned = |from: UiNodeIndex| owned.iter().any(|(index, _)| *index == from);
        let warnings = self.place_owned(graph, &owned, &Inherited { particles: None })?;
        let mut wired = self.wires_into_from(graph, index, None, is_owned)?;
        let default = wired.remove(&SlotPath::of_slot(SlotId::new(DEFAULT_FUNCTION_INPUT)?));
        let producer = match default {
            Some(wire) => wire.producer,
            None => unwired_image_data(graph).into_output_pin(),
        };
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
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        output: &OutputDeclaration,
    ) -> Result<(OutputPins, Vec<Error>)> {
        let returned = match self.interface {
            Some(interface) => returned_function(interface, &output.id),
            None => returned_code_type(self.ui_graph, self.scenes, index, output)?,
        };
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
        if let PinType::ValueFunction(function) = producer.pin_type()
            && output.slot_type.is_function_of_a_position_2d()
        {
            let declared = DataType::Slot(output.slot_type.clone());
            let image_type = baked_data_type(&function, &declared)?;
            let mut baked = match self.scene_render_size {
                Some(size) => HirStored::sampled_at_size(image_type, size)?,
                None => HirStored::at_render_size(image_type)?,
            };
            baked.image.connect(producer)?;
            producer = graph.add_node(baked);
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
        let scene = self.scene_placed_by(ui_node)?;
        let scene = scene.as_ref();
        let interface = scene.interface().ready_or_error()?;
        let owned = (self.index.owned_by.get(&ui_node.id).cloned()).unwrap_or_default();
        let is_owned = |from: UiNodeIndex| owned.iter().any(|(index, _)| *index == from);
        // The wires of UiNodes it does not own, which it places after: a renderer's Table of
        // particles is one, which what it owns reads the shape of.
        let mut wired =
            self.wires_into_from(graph, index, Some(interface), |from| !is_owned(from))?;
        let particles = drawn_particles(interface, &wired, implicit.as_ref())
            .or_else(|| inherited.and_then(|inherited| inherited.particles.clone()));
        let inherited_by_owned = Inherited {
            particles: particles.clone(),
        };
        let mut warnings = self.place_owned(graph, &owned, &inherited_by_owned)?;
        let wired_by_owned = self.wires_into_from(graph, index, Some(interface), is_owned)?;
        let mut not_users: BTreeSet<SlotPath> = wired_by_owned.keys().cloned().collect();
        wired.extend(wired_by_owned);
        if let Some(particles) = &particles {
            let unset = |id: &SlotId| {
                !ui_node.values_set_by_owner.contains_key(id)
                    && !wired.contains_key(&SlotPath::of_slot(id.clone()))
            };
            let shapes = particle_shapes(graph, interface, particles, unset)?;
            not_users.extend(shapes.keys().cloned());
            wired.extend(shapes);
        }
        // A renderer draws its particle scene's particles while nothing is wired into it - here,
        // in a graph, it draws nothing.
        let draws_nothing = self.kind == AuthoredSceneKind::Graph
            && rendered_table_input(interface)
                .is_some_and(|table| !self.is_wired(index, &table.contract.id));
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
        let binding = binding_of(interface, &wired, implicit.as_ref());
        // An input with nothing to read says so before a binding refusing it does.
        let dimension = (binding.as_ref()).map_or(Dimension::default(), |binding| {
            binding.bound_types.dimension()
        });
        verify_functions_wired((interface, scene), &wired, dimension)
            .map_err(pointing_to_a_particle_scene)?;
        let binding = binding.map_err(pointing_to_a_particle_scene)?;
        let bound = self.bound_slots_of(index, interface, &binding)?;
        let update_rate = ui_node
            .update_rate
            .map(|rate| graph.add_node(HirConstant::new(rate.clone())));
        let (mut call, scene_warnings) =
            scene.place(&ui_node.instance_label, &bound, update_rate)?;
        warnings.extend(scene_warnings);
        let wiring = NodeWires::new(self, ui_node, interface, &binding.bound_types, &wired);
        // Its own scale times its scene's: what it places renders at that fraction of the render
        // size, but only its own scale stores its outputs - what the scene's alone shrinks, the
        // scene's image Outputs store (`place_output`), so a scene at 50% does not bake between
        // every UiNode.
        let scale = ui_node.quality.resolution_scale;
        let render_size = if scale.is_one() {
            self.scene_render_size
        } else {
            let within_the_scene = (scale.within(self.ui_graph.resolution_scale))
                .with_context(|| format!("the resolution scale of '{}'", ui_node.instance_label))?;
            scaled_render_size(graph, within_the_scene)
        };
        if let Some(size) = render_size {
            plug_render_size(&mut call, size)?;
        }
        call.call_site = Some(UiNodePath::inside(&self.enclosing, ui_node.id.into()));
        call.bake_setting = ui_node.quality.bake_setting;
        if let Some(implicit) = implicit {
            call.input_pin(implicit.id.as_str())?
                .connect(implicit.producer)?;
        }
        warnings.extend(connect_and_plug(graph, &mut call, &wiring)?);
        let outputs = graph.add_node(call);
        let outputs = match render_size {
            Some(size) if !scale.is_one() => outputs_stored_at(graph, &outputs, size)?,
            Some(_) | None => outputs,
        };
        let passable = PassableUiNode {
            ui_node,
            scene,
            interface,
            wired: &wired,
            not_users: &not_users,
            bound: &bound,
        };
        let read_as_function = self.functions_by_wire(graph, index, &passable)?;
        let placed = Placed {
            outputs,
            read_as_function,
        };
        Ok((placed, warnings))
    }

    /// What each wire out of the UiNode at `index`, placing a scene `passable` describes, whole
    /// into an input reads in place of its value ([`Placed::read_as_function`]): each function
    /// built once, however many wires read it.
    fn functions_by_wire(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        passable: &PassableUiNode,
    ) -> Result<FunctionsByWire> {
        let mut built: BTreeMap<Vec<SlotId>, OutputPin<TypedAtConstruction>> = BTreeMap::new();
        let mut read = HashMap::new();
        // Made for the first wire into an input taking a function: most read a value.
        let mut users_wires = None;
        let wires_out = self.connections_out_of(index).iter();
        for connection in wires_out.filter(|wire| wire.from_output.member.is_root()) {
            let reader = self.readable_interface(connection.to)?;
            let Some(reads) = (reader.as_deref())
                .and_then(|reader| reader.input_contract_at(&connection.to_input))
            else {
                continue;
            };
            if reads.code_functions_read().next().is_none() {
                continue;
            }
            let passable_scene = PassableScene {
                interface: passable.interface,
                label: &passable.ui_node.instance_label,
                users_wires: users_wires.get_or_insert_with(|| passable.users_wires()),
            };
            let function = match passable_scene.read_by(reads)? {
                Ok(None) => continue,
                Ok(Some(function)) => match built.get(&function.arguments) {
                    Some(built) => Ok(built.clone()),
                    None => {
                        let placed = self.place_as_function(graph, passable, &function)?;
                        built.insert(function.arguments, placed.clone());
                        Ok(placed)
                    }
                },
                Err(refusal) => Err(refusal),
            };
            read.insert((connection.to, connection.to_input.clone()), function);
        }
        Ok(read)
    }

    /// The scene `passable` describes as `function`: its inputs other than the function's
    /// arguments wired as it wires them.
    fn place_as_function(
        &self,
        graph: &mut HirGraph,
        passable: &PassableUiNode,
        function: &ReadAsFunction,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let PassableUiNode {
            ui_node,
            scene,
            interface,
            wired,
            bound,
            ..
        } = passable;
        let arguments = &function.arguments;
        let mut function = scene.place_as_function(&ui_node.instance_label, bound, function)?;
        // What is wired into its arguments is their default, never read: a reader passes them.
        let parameters: BTreeMap<SlotPath, Wire> = (wired.iter())
            .filter(|(path, _)| !arguments.contains(&path.slot))
            .map(|(path, wire)| (path.clone(), wire.clone()))
            .collect();
        let wiring = NodeWires::new(self, ui_node, interface, &bound.types, &parameters);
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

/// A scene UiNode being placed, as what a wire out of it may read it as: a function of some of
/// its inputs ([`SceneLowering::functions_by_wire`]).
struct PassableUiNode<'a> {
    ui_node: &'a UiNode,
    scene: &'a Scene,
    interface: &'a Interface,
    /// Every wire into it, what it owns included.
    wired: &'a BTreeMap<SlotPath, Wire>,
    /// The wires of `wired` the user did not wire: from what it owns, a default or a pick, and the
    /// particle shapes it reads.
    not_users: &'a BTreeSet<SlotPath>,
    bound: &'a BoundSlots,
}

impl PassableUiNode<'_> {
    /// What the user wired into its inputs, which alone decides whether it can be passed as a
    /// function: what it owns fills an input only for what reads its value, while a wire reading
    /// it as a function takes it as an argument there.
    fn users_wires(&self) -> UsersWires {
        UsersWires::new((self.interface.inputs.iter()).filter_map(|input| {
            let id = &input.contract.id;
            if self.not_users.contains(&SlotPath::of_slot(id.clone())) {
                return None;
            }
            Some((id.clone(), wired_slot_type(self.wired, id)?))
        }))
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
    let table_id = &rendered_table_input(interface)?.contract.id;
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

/// The binding of a UiNode of `interface` that `wired` wires into: each generic input bound to
/// the type of what is wired into it whole - an output of a UiNode placed before it, and so
/// already bound, or a default function - or what `implicit` feeds into it; each generic
/// parameter its code names to the encoding its producers declare (`Interface::bind`).
pub(super) fn binding_of(
    interface: &Interface,
    wired: &BTreeMap<SlotPath, Wire>,
    implicit: Option<&ImplicitInput>,
) -> Result<Binding> {
    let implicit_type = match implicit {
        Some(implicit) => Some((
            implicit.id,
            (implicit.producer.pin_type().slot_type())
                .internal_context("an implicit input fed no slot type")?,
        )),
        None => None,
    };
    interface.binding(None, |input| match &implicit_type {
        // The particles' Table, of no encoding of its own.
        Some((id, slot_type)) if *id == input => {
            Some(Arriving::encoding_unknown(slot_type.clone()))
        }
        _ => Some(Arriving {
            slot_type: wired_slot_type(wired, input)?,
            encoding: wired_encoding(wired, input),
            conversion: (wired.get(&SlotPath::of_slot(input.clone())))
                .and_then(|wire| wire.conversion.clone()),
        }),
    })
}

/// Whether a wire goes into the input `slot` of the UiNode at `index` of `ui_graph`, whole or
/// into one of its members.
pub(super) fn is_wired(ui_graph: &UiGraph, index: UiNodeIndex, slot: &SlotId) -> bool {
    (ui_graph.connections.iter()).any(|wire| wire.to == index && wire.to_input.slot == *slot)
}

impl SceneLowering<'_> {
    /// What the UiNode at `index` placing a scene of `interface` as `binding` says binds it
    /// to: its types, and the scene wired into each of its inputs calling one on each row -
    /// picked, the UiNode it owns there. A user error where none is.
    fn bound_slots_of(
        &self,
        index: UiNodeIndex,
        interface: &Interface,
        binding: &Binding,
    ) -> Result<BoundSlots> {
        let mut functions = BTreeMap::new();
        for input in interface.inputs_called_on_rows() {
            let id = &input.contract.id;
            let wire = (self.connections_into(index).iter()).find(|wire| wire.to_input.slot == *id);
            let Some(wire) = wire else {
                let label = input.label(binding.bound_types.dimension());
                return Err(
                    user_error!("no scene is wired into or picked for '{label}'")
                        .fix("wire one into it, or pick one in its dropdown"),
                );
            };
            let function = self
                .wired_function(wire.from, &input.contract, &binding.bound_types)
                .with_context(|| format!("the scene wired into '{id}'"))?;
            functions.insert(id.clone(), function);
        }
        Ok(BoundSlots {
            functions,
            types: binding.bound_types.clone(),
            outputs: OutputsAs::Computed,
        })
    }

    /// The scene of the UiNode at `index`, wired into `input`, calling it on each row, on a
    /// placement binding `bound_types`: the column each of its inputs reads, and its compile at
    /// the types it declares, the scenes fed to its own inputs calling one. A user error where it
    /// fits not, or where a wire feeds one of its inputs that calls no scene: a scene called on
    /// each row reads its arguments from what calls it.
    fn wired_function(
        &self,
        index: UiNodeIndex,
        input: &InputSlotContract,
        bound_types: &BoundTypes,
    ) -> Result<BoundFunction> {
        let ui_node = self.ui_node(index)?;
        if !ui_node.kind.places_a_scene() {
            return Err(user_error!(
                "'{}' places no scene to call as a function",
                ui_node.instance_label
            )
            .fix("wire a node placing a scene into the input instead"));
        }
        if let UiNodeKind::Scene(placed) = &ui_node.kind
            && self.scenes.name(placed.scene).is_none()
        {
            return Err(
                user_error!("the scene of '{}' is gone", ui_node.instance_label)
                    .fix("pick another one in its dropdown"),
            );
        }
        let scene = self.scene_placed_by(ui_node)?;
        let interface = scene.interface().ready_or_error()?;
        // TODO(Functions) the inputs of a scene called on each row that read no column as
        // captures: what is wired into them, or set on them.
        let captured = (self.connections_into(index).iter()).find(|wire| {
            (interface.input(wire.to_input.slot.as_str()))
                .is_some_and(|input| !input.contract.is_called_on_rows())
        });
        if let Some(captured) = captured {
            return Err(unsupported_error!(
                "'{}' is called as a function, and a wire feeds its input '{}'",
                ui_node.instance_label,
                captured.to_input
            )
            .fix("unwire it: a scene called as a function takes its inputs from what calls it"));
        }
        let rows_read = (input.verify_called_on_rows(interface, bound_types))
            .with_context(|| format!("'{}' does not fit it", ui_node.instance_label))?
            .with_internal_context(|| {
                format!(
                    "'{}' is called on the rows of a Table its caller does not bind",
                    ui_node.instance_label
                )
            })?;
        // TODO(Functions) bind a generic scene's inputs to the columns they read, which
        // `verify_called_on_rows` refuses until then.
        let own = self.bound_slots_of(index, interface, &interface.unbound_binding())?;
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

/// The graph's render size times `scale`, where `scale` is not 1.
pub(super) fn scaled_render_size(
    graph: &mut HirGraph,
    scale: ResolutionScale,
) -> Option<OutputPin<DtyImageSize>> {
    if scale.is_one() {
        return None;
    }
    let mut size = HirScaledImageSize::new(scale);
    size.size.connect(graph.render_size());
    Some(graph.add_node(size))
}

/// Plugs each pin of `call` playing the render size with `size`: what it places renders at that
/// size, inheriting it through the role.
fn plug_render_size(call: &mut dyn InputPinGroup, size: OutputPin<DtyImageSize>) -> Result<()> {
    for pin in call.input_pins_mut() {
        let plays_render_size = pin
            .role()
            .and_then(Role::inherited)
            .is_some_and(|role| matches!(role, InheritedRole::RenderSize { .. }));
        if plays_render_size && pin.from().is_none() {
            pin.connect(size.into_output_pin())?;
        }
    }
    Ok(())
}

/// `outputs`, each function of a 2D position stored at `size`: what a UiNode at a resolution scale
/// outputs, which its readers sample at their own size.
fn outputs_stored_at(
    graph: &mut HirGraph,
    outputs: &OutputPins,
    size: OutputPin<DtyImageSize>,
) -> Result<OutputPins> {
    let stored = (outputs.iter())
        .map(|(name, output)| Ok((name.to_owned(), output_stored_at(graph, output, size)?)))
        .collect::<Result<_>>()?;
    Ok(OutputPins::new(stored))
}

/// Whether a function of `form` computed by a UiNode, or a graph, at a resolution scale of its own
/// is stored at it ([`output_stored_at`]): a function of a 2D position.
pub(crate) fn is_stored_at_a_resolution_scale(form: &Form) -> bool {
    GridShape::of_function(form) == Some(GridShape::Texture2D)
}

/// `output` stored at `size` where it is a function of a 2D position, else as it is.
pub(super) fn output_stored_at(
    graph: &mut HirGraph,
    output: &OutputPin<TypedAtConstruction>,
    size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let PinType::ValueFunction(function) = output.pin_type() else {
        return Ok(output.clone());
    };
    if !is_stored_at_a_resolution_scale(&function.form) {
        return Ok(output.clone());
    }
    let image_type = DataType::Slot(SlotType::Leaf(function.leaf_type()));
    let mut stored = HirStored::sampled_at_size(image_type, size)?;
    stored.image.connect(output.clone())?;
    Ok(graph.add_node(stored))
}
