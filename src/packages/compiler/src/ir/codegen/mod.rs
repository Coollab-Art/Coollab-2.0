//! Generates the `Executable` the runtime runs from one unit's `IrGraph`: the
//! unit's flat, runnable `DataFunction`, and the functions it calls. Each
//! IrNode lowers to a `GeneratedNode` (`Lower`) - an operation appended to the
//! ordered execution list, or an `Operand` read on reference: a constant, a
//! value of the simulation's store, or one of the function's *parameters* (`HirParameterDyn`,
//! `Operand::Parameter`). A Bundle exists only until here: it lowers to its
//! *parts*, the operands of its leaves (`SlotType::leaves`), a Bundle
//! parameter, output or call argument to one per part. What the unit calls -
//! a scene a `HirCall` places, a gated container's body (a switcher scene, a
//! state's seed, a `HirMatchOption` case) - is a `Callee`, a unit
//! compiled on its own, in a task of its own, and linked into the executable. An
//! unplugged pin is a codegen error. See `85-IrGraph and OpList.md` and
//! `222-Flat Module.md`.

mod bindings;
mod lower;
#[cfg(test)]
mod tests;

use super::*;
use crate::Callee;
use crate::pin::{self, PinKind, TypedAtConstruction};
use crate::role_input;
use runtime::UiNodePath;
use runtime::operations::prelude::Parameter;
use slots::{InheritedRole, Role, SlotType, add_inherited_role, leaf_ranges};
use std::collections::BTreeMap;
// The generated, thin pin - not the compiler's fat `pin::InputPin` (see
// `116-Ir Prefix and Pin Type Naming.md`).
use runtime::operations::input_pin::{InputPin, UntypedInputPin};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, internal_error};

/// Codegens an expanded root graph into an executable whose entry it is - its
/// outputs are the entry's, in order - and what compiled degraded. Its
/// conversions and mip chains are already in (`insert_conversions`, which
/// `compile_unit` runs first). Every callee the graph holds starts
/// compiling, each in a child task of `task`, before any is awaited; the
/// graph is lowered once they all have, linking each, and keeping each alive as long as the
/// executable lives.
#[tracing::instrument(skip_all)]
pub async fn codegen(mut root: IrGraph, task: &TaskContext) -> Result<(Executable, Vec<Error>)> {
    let mut callees: Vec<Callee> = Vec::new();
    for callee in root.callees() {
        // The IrNodes reaching one state share its seed.
        if !callees.iter().any(|started| started.is_same(&callee)) {
            callees.push(callee);
        }
    }
    let started: Vec<_> = callees
        .iter()
        .map(|callee| callee.start_compile(task))
        .collect();
    for compile in started {
        compile.await?;
    }
    pass_roles_callees_read(&mut root)?;
    let mut builder = ExecutableBuilder::new();
    for callee in callees {
        builder.keep_alive(callee.keep_alive_handle());
    }
    let (entry, warnings) = codegen_function(&root, &mut builder)?;
    Ok((builder.finish(entry)?, warnings))
}

/// Passes each call its callee, and each container its bodies, the inherited roles they compiled
/// to read beyond what it passes - those their compile adds, the render size of a bake
/// `insert_bakes` places, and the longer audio window a callee of theirs hears -, from this unit's
/// own parameter of that role (declared if missing, its window widened if shorter), so this unit's
/// caller in turn passes it.
fn pass_roles_callees_read(graph: &mut IrGraph) -> Result<()> {
    for index in 0..graph.nodes.len() {
        let Some(node) = graph.nodes.get(index) else {
            continue;
        };
        for role in unpassed_roles_read(node)? {
            let producer = graph.role_parameter(role.clone());
            let node = (graph.nodes.get_mut(index))
                .with_internal_context(|| format!("the IrNode {index} is gone"))?;
            pass_role(node, &role, producer)?;
        }
    }
    Ok(())
}

/// The inherited roles what `node` calls - a call's callee, a container's bodies -, compiled,
/// reads beyond what `node` passes it: those it passes none of, and those it passes a shorter
/// audio window of, as the longer one.
fn unpassed_roles_read(node: &IrNode) -> Result<Vec<InheritedRole>> {
    match node {
        IrNode::Call(call) => (call.unpassed_roles_read()).map_err(|error| call.at_node(error)),
        IrNode::ForEachRow(for_each_row) => (for_each_row.call.unpassed_roles_read())
            .map_err(|error| for_each_row.call.at_node(error)),
        IrNode::Switcher(switcher) => {
            unforwarded_roles_read(switcher.role_inputs(), &switcher.bodies())
        }
        IrNode::MatchOption(match_option) => unforwarded_roles_read(
            &match_option.role_inputs,
            &[match_option.some(), match_option.none()],
        ),
        IrNode::StateRead(read) => unforwarded_roles_read(&read.role_inputs, &[&read.state.seed]),
        _ => Ok(Vec::new()),
    }
}

/// Makes `node` pass `role`, which `producer` gives, to what it calls: one of the roles
/// [`unpassed_roles_read`] found.
fn pass_role(
    node: &mut IrNode,
    role: &InheritedRole,
    producer: pin::OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let role_inputs = match node {
        IrNode::Call(call) => return call.pass_role(role, producer),
        IrNode::ForEachRow(for_each_row) => return for_each_row.pass_role(role, producer),
        IrNode::Switcher(switcher) => switcher.role_inputs_mut(),
        IrNode::MatchOption(match_option) => &mut match_option.role_inputs,
        IrNode::StateRead(read) => &mut read.role_inputs,
        node => {
            return Err(internal_error!(
                "{} calls nothing it could pass the {role} role",
                node.display_name()
            ));
        }
    };
    pass_role_through(role_inputs, role, producer)
}

/// Makes `pins`, those of a node passing inherited roles to what it calls, pass `role`, which
/// `producer` gives: the pin playing it, which plays it shorter, plays it whole, else a new one.
pub(super) fn pass_role_through(
    pins: &mut Vec<pin::InputPin<TypedAtConstruction>>,
    role: &InheritedRole,
    producer: pin::OutputPin<TypedAtConstruction>,
) -> Result<()> {
    match pins.iter_mut().find(|pin| pin.plays(role)) {
        Some(pin) => {
            pin.role = Some(Role::Inherited(role.clone()));
            pin.connect(producer)
        }
        None => {
            let mut pin = role_input(role);
            pin.connect(producer)?;
            pins.push(pin);
            Ok(())
        }
    }
}

/// `read`, a role a callee reads, where `passed`, the role a pin passes it, is the same role
/// shorter - an audio window -: the role the pin must pass instead.
pub(super) fn widened(passed: &InheritedRole, read: &InheritedRole) -> Option<InheritedRole> {
    let merged = passed.merged_with(read);
    (passed.is_same_role_as(read) && merged != *passed).then_some(merged)
}

/// The inherited roles `bodies`, compiled, read that none of their container's `role_inputs`
/// plays, or plays shorter, each once, as its readers merge it (`InheritedRole::merged_with`).
fn unforwarded_roles_read(
    role_inputs: &[pin::InputPin<TypedAtConstruction>],
    bodies: &[&Callee],
) -> Result<Vec<InheritedRole>> {
    let mut roles = Vec::new();
    for body in bodies {
        for role in body_roles_read(body)? {
            let played = (role_inputs.iter())
                .find(|input| input.plays(&role))
                .and_then(|input| input.role.as_ref().and_then(Role::inherited));
            match played {
                None => add_inherited_role(&mut roles, role),
                Some(played) => {
                    if let Some(widened) = widened(played, &role) {
                        add_inherited_role(&mut roles, widened);
                    }
                }
            }
        }
    }
    Ok(roles)
}

/// The roles the gated body `callee`, compiled, reads past its positional parameters, in order:
/// those it declares before it compiles (`Callee::body_roles`), each as its compile reads it - an
/// audio window widened by a callee of its hearing a longer one -, then those its compile adds.
fn body_roles_read(callee: &Callee) -> Result<Vec<InheritedRole>> {
    let parameters = &callee
        .compiled()?
        .executable
        .entry_function()
        .code
        .parameters;
    let mut passed = 0;
    for parameter in callee.body_parameters() {
        passed += leaf_data_types(parameter.data()?).len();
    }
    let mut roles = Vec::new();
    for declared in callee.body_roles() {
        let compiled = (parameters.get(&passed)).and_then(Parameter::inherited_role);
        roles.push(compiled.map_or_else(|| declared.clone(), |read| declared.merged_with(read)));
        passed += leaf_data_types(&DataType::Slot(declared.slot_type())).len();
    }
    let added = roles_read_past(parameters, passed, || {
        format!("the container of {}", callee.name())
    })?;
    Ok([roles, added].concat())
}

/// The inherited roles `parameters` play from the index `passed` on, in order: a role whose value
/// is a Bundle is its first part's parameter alone, passing it passing them all. A parameter there
/// playing no role is our bug, which `caller` names the caller of.
pub(super) fn roles_read_past(
    parameters: &BTreeMap<usize, Parameter>,
    passed: usize,
    caller: impl Fn() -> String,
) -> Result<Vec<InheritedRole>> {
    (parameters.range(passed..))
        .filter(|(_, parameter)| parameter.role_part == 0)
        .map(|(index, parameter)| {
            parameter.inherited_role().cloned().with_internal_context(|| {
                format!(
                    "{} passes {passed} arguments, but what it calls reads its parameter {index}, which plays no inherited role",
                    caller()
                )
            })
        })
        .collect()
}

/// The function of one unit of an executable being built, not added yet, and
/// what its callees compiled degraded: the functions it calls are linked
/// into `builder`.
fn codegen_function(
    graph: &IrGraph,
    builder: &mut ExecutableBuilder,
) -> Result<(DataFunction, Vec<Error>)> {
    let mut codegen = Codegen {
        nodes: &graph.nodes,
        parameter_parts: parameter_parts(&graph.nodes)?,
        generated: HashMap::new(),
        out: DataFunction::default(),
        builder,
        written_states: HashSet::new(),
        declared_states: HashMap::new(),
        placed_calls: HashSet::new(),
        warnings: Vec::new(),
        placed_for: &graph.placed_for,
        lowering_for: None,
    };
    // Every operation runs, referenced or not (a sink is never referenced),
    // in IrNode order; an operand is added when first referenced.
    for (index, node) in graph.nodes.iter().enumerate() {
        if node.lowers_to() == LowersTo::Operation {
            codegen.resolve_node(NodeIndex(index))?;
        }
    }
    // A Bundle output is one output per leaf part.
    for output in &graph.outputs {
        let parts = codegen.output_parts(output.from)?;
        let data_type = output.pin_type.data()?;
        let data_types = leaf_data_types(data_type);
        if parts.len() != data_types.len() {
            return Err(internal_error!(
                "the output '{}' is a {} of {} parts, but its producer gives {}",
                output.name,
                data_type,
                data_types.len(),
                parts.len()
            ));
        }
        for (from, data_type) in parts.iter().zip(data_types) {
            codegen
                .out
                .code
                .outputs
                .push(DataFunctionOutput { from, data_type });
        }
    }
    codegen.verify_states_written()?;
    Ok((codegen.out, codegen.warnings))
}

/// Where the parts of each parameter of the unit of `nodes` sit among those
/// a call passes, by the parameter's position: a Bundle parameter takes one
/// per part (`DataType::part_count`), the next one following them. Every
/// position up to the last one read must have an IrNode, which says its type.
fn parameter_parts(nodes: &[IrNode]) -> Result<Vec<Range<usize>>> {
    let mut data_types: Vec<Option<DataType>> = Vec::new();
    for node in nodes {
        let IrNode::Parameter(parameter) = node else {
            continue;
        };
        if data_types.len() <= parameter.index {
            data_types.resize(parameter.index + 1, None);
        }
        let data_type = parameter.pin_type.data()?;
        match &mut data_types[parameter.index] {
            Some(declared) if *declared != *data_type => {
                return Err(internal_error!(
                    "the parameter {} is read as {declared} and as {data_type}",
                    parameter.index,
                ));
            }
            Some(_) => {}
            declared @ None => *declared = Some(data_type.clone()),
        }
    }
    let part_counts = data_types
        .iter()
        .enumerate()
        .map(|(position, data_type)| {
            data_type
                .as_ref()
                .map(DataType::part_count)
                .with_internal_context(|| {
                    format!("no node reads the parameter {position}, so its parts are unknown")
                })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(leaf_ranges(part_counts).collect())
}

/// How codegen lowers one kind of IrNode into the function. Derived by
/// `#[hir_node(op = OpX)]` for an IrNode whose pins and config map field for
/// field onto its op; implemented in `lower.rs` for the IrNodes with logic of
/// their own and for the operands. Every `IrNode` variant's payload implements
/// it, so a new variant cannot be forgotten.
pub(crate) trait Lower {
    fn lowers_to(&self) -> LowersTo;

    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode>;
}

/// What an IrNode lowers to, which says when it is lowered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LowersTo {
    /// Run whether or not something reads it, in IrNode order.
    Operation,
    /// Added when first referenced.
    Operand,
}

/// The state of one unit's codegen.
pub(crate) struct Codegen<'a> {
    /// The unit's IrNodes, addressed by `NodeIndex`.
    nodes: &'a [IrNode],
    /// Where the parts of each of the function's parameters, by position,
    /// sit among the parameters a call passes: one per part.
    parameter_parts: Vec<Range<usize>>,
    /// What each IrNode already lowered to: a producer feeding several
    /// consumers lowers once.
    generated: HashMap<NodeIndex, Lowered>,
    out: DataFunction,
    /// Where the functions this unit calls are linked.
    builder: &'a mut ExecutableBuilder,
    /// What the callees it links compiled degraded.
    warnings: Vec<Error>,
    /// The states a `StateWrite` of the unit writes: each has one writer.
    written_states: HashSet<StateId>,
    /// The spec each state was declared with, and what its seed arguments
    /// lowered to, which every other IrNode reaching it must share.
    declared_states: HashMap<StateId, (StateSpecDyn, Vec<UntypedInputPin>)>,
    /// The sites of the unit's calls: each places one, which its callee's
    /// state is kept under.
    placed_calls: HashSet<UiNodePath>,
    /// The UiNode each IrNode was added for (`IrGraph::placing_for`).
    placed_for: &'a HashMap<NodeIndex, AuthoredId>,
    /// The UiNode the IrNode being lowered was added for: what its ops serve.
    lowering_for: Option<AuthoredId>,
}

/// What an IrNode lowered to. An operation's outputs are indexed on its one
/// op, a Bundle output taking one per leaf part; anything else is a single
/// operand used as is, or a Bundle's parts. See
/// `125-Multi-Output Operations.md`.
#[derive(Clone)]
pub(crate) enum GeneratedNode {
    Operation(OpIndex),
    Operand(Operand),
    /// A Bundle, which the runtime never sees: its leaf parts' operands,
    /// in the order of `SlotType::leaves`.
    Parts(Rc<[Operand]>),
}

/// A `GeneratedNode` as its readers find it: an op with where its IrNode's
/// outputs' parts sit among the op's, computed once.
#[derive(Clone)]
enum Lowered {
    Operation(OpIndex, OpOutputs),
    Operand(Operand),
    Parts(Rc<[Operand]>),
}

/// Where the parts of an op's IrNode's outputs sit among the op's outputs: an
/// output after a Bundle starts past all of the Bundle's.
#[derive(Clone)]
enum OpOutputs {
    /// No output is a Bundle: each is one part, at its own index.
    OnePartEach { count: usize },
    /// By output, its parts.
    Parts(Rc<[Range<usize>]>),
}

impl OpOutputs {
    // TODO(Slots) verify that each op outputs as many parts as its IrNode's
    // output specs hold, once an op can say how many it outputs (an
    // `OpTraits` property): an IrNode and its op that disagree shift every
    // output after the first mismatch.
    fn of(node: &IrNode) -> Result<Self> {
        let data_types = (node.output_pin_specs().into_iter())
            .map(|spec| spec.pin_type.into_data_type())
            .collect::<Result<Vec<_>>>()?;
        let has_a_bundle = (data_types.iter())
            .any(|data_type| matches!(data_type, DataType::Slot(SlotType::Bundle { .. })));
        if !has_a_bundle {
            return Ok(OpOutputs::OnePartEach {
                count: data_types.len(),
            });
        }
        Ok(OpOutputs::Parts(
            leaf_ranges(data_types.iter().map(DataType::part_count)).collect(),
        ))
    }

    /// The parts of its output `output`.
    fn parts(&self, output: usize) -> Option<Range<usize>> {
        match self {
            OpOutputs::OnePartEach { count } => (output < *count).then(|| output..output + 1),
            OpOutputs::Parts(parts) => parts.get(output).cloned(),
        }
    }
}

/// The operands of one output's parts (`Codegen::output_parts`).
pub(crate) enum OutputParts {
    /// These outputs of an op.
    Op {
        op: OpIndex,
        outputs: Range<usize>,
    },
    Operand(Operand),
    Parts(Rc<[Operand]>),
}

impl OutputParts {
    pub(crate) fn len(&self) -> usize {
        match self {
            OutputParts::Op { outputs, .. } => outputs.len(),
            OutputParts::Operand(_) => 1,
            OutputParts::Parts(parts) => parts.len(),
        }
    }

    pub(crate) fn get(&self, index: usize) -> Option<Operand> {
        match self {
            OutputParts::Op { op, outputs } => (index < outputs.len()).then(|| Operand::Op {
                op: *op,
                output: outputs.start + index,
            }),
            OutputParts::Operand(operand) => (index == 0).then_some(*operand),
            OutputParts::Parts(parts) => parts.get(index).copied(),
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Operand> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }
}

/// The data types of `data_type`'s leaf parts (`SlotType::leaves`): itself
/// unless it is a Bundle.
pub(crate) fn leaf_data_types(data_type: &DataType) -> Vec<DataType> {
    match data_type {
        DataType::Slot(slot_type @ SlotType::Bundle { .. }) => slot_type
            .leaf_types()
            .into_iter()
            .map(|leaf| DataType::Slot(leaf.into()))
            .collect(),
        DataType::Slot(SlotType::Leaf(_))
        | DataType::Plumbing { .. }
        | DataType::AnyImage { .. } => {
            vec![data_type.clone()]
        }
    }
}

impl Codegen<'_> {
    /// Appends `operation` to the function's execution list, named by
    /// `label`, the UiNode the IrNode lowered serves its origin's
    /// (`IrGraph::placing_for`).
    pub(crate) fn add_operation(
        &mut self,
        operation: Operation,
        label: Option<String>,
    ) -> GeneratedNode {
        let origin = OpOrigin {
            label,
            ui_node: self.lowering_for,
        };
        GeneratedNode::Operation(self.out.add_operation(operation, origin))
    }

    /// The function's parameter at `position`, one per part of `data_type`
    /// (`SlotType::leaves`), which the caller passes: a leaf one playing
    /// `role`, a Bundle's parts each playing its own member's role
    /// (`SlotType::leaf_roles`), so a driver answers a role played by a
    /// member. A Bundle playing an inherited role itself (the audio Table)
    /// instead gives each part that role, with its index in `role_part`: the
    /// driver answers all its parts in one call. Errors when two IrNodes read
    /// one as two.
    pub(crate) fn lower_parameter(
        &mut self,
        position: usize,
        data_type: &DataType,
        role: Option<&Role>,
        name: Option<&str>,
    ) -> Result<GeneratedNode> {
        let first = self
            .parameter_parts
            .get(position)
            .with_internal_context(|| format!("the function has no parameter {position}"))?
            .start;
        if !matches!(data_type, DataType::Slot(SlotType::Bundle { .. })) {
            return Ok(GeneratedNode::Operand(
                self.parameter(first, data_type, role, 0, name)?,
            ));
        }
        let inherited = role.filter(|role| role.is_inherited());
        let part_types = leaf_data_types(data_type);
        let roles = match (data_type, inherited) {
            (DataType::Slot(slot_type), None) => slot_type.leaf_roles(role),
            (DataType::Slot(_), Some(_))
            | (DataType::Plumbing { .. } | DataType::AnyImage { .. }, _) => {
                vec![role.cloned(); part_types.len()]
            }
        };
        let parts = part_types
            .iter()
            .zip(&roles)
            .enumerate()
            .map(|(offset, (part, role))| {
                let role_part = if inherited.is_some() { offset } else { 0 };
                self.parameter(first + offset, part, role.as_ref(), role_part, None)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(GeneratedNode::Parts(parts.into()))
    }

    /// The function's parameter `index`, which the caller passes as a
    /// `data_type`, playing `role` as its part `role_part`, reading the input
    /// `name`. Errors when two IrNodes read it as two types or roles - but for
    /// one inherited role read by two readers asking two values of it, merged
    /// (`InheritedRole::merged_with`). Two names are no conflict: the first stays.
    // TODO(Compiler) a nested graph's unplugged positional parameter reads
    // the unit's of its index under its own name (`expand_children`).
    fn parameter(
        &mut self,
        index: usize,
        data_type: &DataType,
        role: Option<&Role>,
        role_part: usize,
        name: Option<&str>,
    ) -> Result<Operand> {
        let read = Parameter {
            data_type: data_type.clone(),
            role: role.cloned(),
            role_part,
            name: name.map(str::to_owned),
        };
        let Some(declared) = self.out.code.parameters.get_mut(&index) else {
            self.out.code.parameters.insert(index, read);
            return Ok(Operand::Parameter(index));
        };
        let role = match (&declared.role, &read.role) {
            (None, None) => Some(None),
            (Some(declared), Some(read)) => declared.merged_with(read).map(Some),
            (Some(_), None) | (None, Some(_)) => None,
        };
        let Some(role) = role.filter(|_| {
            declared.data_type == read.data_type && declared.role_part == read.role_part
        }) else {
            return Err(internal_error!(
                "the parameter {index} is read as {declared:?} and as {read:?}"
            ));
        };
        declared.role = role;
        if declared.name.is_none() {
            declared.name = read.name;
        }
        Ok(Operand::Parameter(index))
    }

    /// The generated pin reading what `pin` is plugged into.
    pub(crate) fn lower_pin<K: PinKind>(
        &mut self,
        pin: &crate::pin::InputPin<K>,
    ) -> Result<InputPin<K>> {
        Ok(InputPin::new(self.resolve_pin(pin)?))
    }

    /// `lower_pin` for a pin that may not exist: absent stays `None`.
    pub(crate) fn lower_optional_pin<K: PinKind>(
        &mut self,
        pin: &Option<crate::pin::InputPin<K>>,
    ) -> Result<Option<InputPin<K>>> {
        pin.as_ref().map(|pin| self.lower_pin(pin)).transpose()
    }

    /// `lower_pin` for each pin, in order.
    pub(crate) fn lower_pins<K: PinKind>(
        &mut self,
        pins: &[crate::pin::InputPin<K>],
    ) -> Result<Vec<InputPin<K>>> {
        pins.iter().map(|pin| self.lower_pin(pin)).collect()
    }

    /// `lower_pin` for an input whose data type the op only knows at run time.
    pub(crate) fn lower_untyped_pin<K: PinKind>(
        &mut self,
        pin: &crate::pin::InputPin<K>,
    ) -> Result<UntypedInputPin> {
        Ok(UntypedInputPin {
            from: self.resolve_pin(pin)?,
        })
    }

    /// What `pin` is plugged into, lowered. An unplugged pin is our bug: a UI
    /// plugs every pin the user leaves alone.
    fn resolve_pin(&mut self, pin: &dyn InputPinView) -> Result<Operand> {
        let from = pin
            .from()
            .with_internal_context(|| format!("input pin '{}' is unplugged", pin.name()))?;
        self.resolve_leaf_output(from)
    }

    /// What a leaf pin wired to `output` reads.
    fn resolve_leaf_output(&mut self, output: OutputPinAddress) -> Result<Operand> {
        let parts = self.output_parts(output)?;
        match (parts.len(), parts.get(0)) {
            (1, Some(operand)) => Ok(operand),
            (count, _) => Err(internal_error!(
                "a leaf pin reads an output of {count} parts"
            )),
        }
    }

    /// What the parts of a Bundle `pin` asks, or the one a leaf pin does,
    /// read: picked from its producer's parts, member by member, as `connect`
    /// matched them (`SlotType::matched_leaves`), in the order of the pin's
    /// own parts. A member the pin does not ask is not read.
    pub(crate) fn resolve_input_parts(&mut self, pin: &dyn InputPinView) -> Result<Vec<Operand>> {
        let from = pin
            .from()
            .with_internal_context(|| format!("input pin '{}' is unplugged", pin.name()))?;
        let wanted = pin.pin_type().into_data_type()?;
        let Some(wanted_slot @ SlotType::Bundle { .. }) = wanted.as_slot() else {
            return Ok(vec![self.resolve_leaf_output(from)?]);
        };
        let produced = output_spec(self.nodes, from)?.pin_type.into_data_type()?;
        let matched = produced
            .as_slot()
            .and_then(|slot_type| slot_type.matched_leaves(wanted_slot))
            .with_internal_context(|| {
                format!(
                    "the pin '{}' asks a {wanted:?}, which its producer's {produced:?} does not hold",
                    pin.name()
                )
            })?;
        let parts = self.output_parts(from)?;
        matched
            .into_iter()
            .map(|leaf| {
                parts
                    .get(leaf.produced_index)
                    .internal_context("a Bundle part out of its producer's")
            })
            .collect()
    }

    /// Every part of the output at `pin`: one operand unless it is a
    /// Bundle.
    fn output_parts(&mut self, pin: OutputPinAddress) -> Result<OutputParts> {
        match self.resolve_node(pin.node)? {
            Lowered::Operation(op, outputs) => {
                let outputs = outputs.parts(pin.output).with_internal_context(|| {
                    format!("no output {} at {:?}", pin.output, pin.node)
                })?;
                Ok(OutputParts::Op { op, outputs })
            }
            Lowered::Operand(operand) => {
                if pin.output != 0 {
                    return Err(internal_error!(
                        "an operand is addressed at output {}",
                        pin.output
                    ));
                }
                Ok(OutputParts::Operand(operand))
            }
            Lowered::Parts(parts) => {
                if pin.output != 0 {
                    return Err(internal_error!(
                        "a Bundle is addressed at output {}",
                        pin.output
                    ));
                }
                Ok(OutputParts::Parts(parts))
            }
        }
    }

    /// The IrNode at `index`, lowered the first time it is asked for. This is
    /// where the operation/operand distinction is (re)introduced - the IR has
    /// none. See `91-IrNode Unification.md`.
    fn resolve_node(&mut self, index: NodeIndex) -> Result<Lowered> {
        if let Some(lowered) = self.generated.get(&index) {
            return Ok(lowered.clone());
        }
        let nodes = self.nodes;
        let node = nodes
            .get(index.0)
            .with_internal_context(|| format!("no node at {index:?}"))?;
        // An IrNode lowering resolves its producers first, which serve their own UiNodes.
        let lowering_for =
            std::mem::replace(&mut self.lowering_for, self.placed_for.get(&index).copied());
        let generated = node.lower(self);
        self.lowering_for = lowering_for;
        let lowered = match generated? {
            GeneratedNode::Operation(op) => Lowered::Operation(op, OpOutputs::of(node)?),
            GeneratedNode::Operand(operand) => Lowered::Operand(operand),
            GeneratedNode::Parts(parts) => Lowered::Parts(parts),
        };
        self.generated.insert(index, lowered.clone());
        Ok(lowered)
    }

    /// Declares `state` on the function, its seed linked as a function of
    /// the executable - like a Switcher scene - and lowers `seed_arguments`, a
    /// Bundle passing one argument per part. Every IrNode reaching a state
    /// declares it, so they must agree: on its type and depth, on its seed
    /// by sharing it (one `StateSpec`, cloned), and on what feeds its seed's
    /// arguments, which stamp what the write writes and what the reads see.
    fn declare_state(
        &mut self,
        state: &StateSpecDyn,
        seed_arguments: &[pin::InputPin<TypedAtConstruction>],
    ) -> Result<Vec<UntypedInputPin>> {
        let mut lowered = Vec::new();
        for pin in seed_arguments {
            lowered.extend(
                self.resolve_input_parts(pin)?
                    .into_iter()
                    .map(|from| UntypedInputPin { from }),
            );
        }
        let Some((declared, declared_arguments)) = self.declared_states.get(&state.id) else {
            let seed = self.link_body(&state.seed)?;
            self.out.code.states.insert(
                state.id,
                StateDeclaration {
                    data_type: state.data_type.clone(),
                    history_depth: state.history_depth,
                    seed,
                    seeded_together_with: state.seeded_together_with.clone(),
                },
            );
            self.declared_states
                .insert(state.id, (state.clone(), lowered.clone()));
            return Ok(lowered);
        };
        let agrees = declared.data_type == state.data_type
            && declared.history_depth == state.history_depth
            && declared.seed.is_same(&state.seed)
            && declared.seeded_together_with == state.seeded_together_with
            && declared_arguments
                .iter()
                .map(|pin| pin.from)
                .eq(lowered.iter().map(|pin| pin.from));
        // A disagreement is our bug, not the user's: a format names its states
        // uniquely within a function (an ISF declares one per TARGET), and a
        // scene is a function of its own.
        if !agrees {
            return Err(internal_error!(
                "two nodes declare the state {:?} differently: one holds {:?}, {} steps deep, the other {:?}, {} steps deep, or another seed, or other seed arguments",
                state.id,
                declared.data_type,
                declared.history_depth,
                state.data_type,
                state.history_depth,
            ));
        }
        Ok(lowered)
    }

    /// Every state the function declares is written in it: a read whose
    /// write is in another function - a body, or the graph calling it -
    /// would show its seed forever. Only our code builds state
    /// IrNodes, so a miss is our bug.
    fn verify_states_written(&self) -> Result<()> {
        for id in self.out.code.states.keys() {
            if !self.written_states.contains(id) {
                return Err(internal_error!(
                    "the state {id:?} is read but never written in the same graph: it would always show its seed"
                ));
            }
        }
        Ok(())
    }

    /// A container's `role_inputs`, lowered part by part - a role whose value is a Bundle, the
    /// audio, passed as a parameter per part, as a call passes it -, and for each of its `bodies`
    /// (in the order of its op's bodies, `CallIndex::body`) which of those parts fill its role
    /// parameters. A role a body reads that the container has no pin of is our bug: the container
    /// builds its pins from its bodies' (`forwarded_role_inputs`), and adds those their compile
    /// adds (`pass_roles_callees_read`).
    fn forwarded_roles(
        &mut self,
        role_inputs: &[pin::InputPin<TypedAtConstruction>],
        bodies: &[&Callee],
    ) -> Result<ForwardedRoles> {
        let mut inputs = Vec::new();
        let mut parts_of_input: Vec<Range<usize>> = Vec::new();
        for input in role_inputs {
            let start = inputs.len();
            for from in self.resolve_input_parts(input)? {
                inputs.push(UntypedInputPin { from });
            }
            parts_of_input.push(start..inputs.len());
        }
        let per_body = bodies
            .iter()
            .map(|callee| {
                let mut parts = Vec::new();
                for role in body_roles_read(callee)? {
                    let input = (role_inputs.iter())
                        .position(|input| input.plays(&role))
                        .with_internal_context(|| {
                            format!("a container has no pin of the {role} role its body reads")
                        })?;
                    parts.extend(parts_of_input[input].clone());
                }
                Ok(parts)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(ForwardedRoles { inputs, per_body })
    }

    /// Links the gated body `callee`, compiled already, and keeps its
    /// warnings: the id of the function the container calls.
    fn link_body(&mut self, callee: &Callee) -> Result<DataFunctionId> {
        let compiled = callee.compiled()?;
        self.warnings.extend(compiled.warnings.iter().cloned());
        Ok(self.builder.link(&compiled.executable))
    }
}
