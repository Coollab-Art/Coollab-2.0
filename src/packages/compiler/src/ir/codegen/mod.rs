//! Generates the `Module` the runtime runs from one unit's `IrGraph`: the
//! unit's flat, executable `Function`, and the functions it calls. Each IR
//! node lowers to a `GeneratedNode` (`Lower`) - an operation appended to the
//! ordered execution list, or an `Operand` read on reference: a constant, a
//! variable, the render size, or one of the function's *parameters*
//! (`DtnParameter`, `Operand::Parameter`). What the unit calls - a scene a `DtnCall` places,
//! a gated container's body (a switcher scene, a state's initial value, a
//! `PerChannel` body) - is a `Callee`, a unit compiled on its own, in a task
//! of its own, and linked into the module. An unplugged pin is a codegen
//! error. See `85-IrGraph and OpList.md` and `222-Flat Module.md`.

mod bindings;
mod lower;
#[cfg(test)]
mod tests;

use super::*;
use crate::Callee;
use crate::pin::{self, TypedAtConstruction};
use runtime::operations::AuthoredId;
use slots::Role;
// The generated, thin pin - not the compiler's fat `pin::InputPin` (see
// `116-Ir Prefix and Pin Type Naming.md`).
use runtime::operations::input_pin::{InputPin, UntypedInputPin};
use std::collections::{HashMap, HashSet};
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, internal_error};

/// Codegens an expanded root graph into a module whose entry it is - its
/// first output is the entry's output - and what compiled degraded. Its
/// images read above level 0 get their mip chains first
/// (`place_mip_chains`). Every callee the graph holds starts compiling, each
/// in a child task of `task`, before any is awaited; the graph is lowered
/// once they all have, linking each.
#[tracing::instrument(skip_all)]
pub async fn codegen(mut root: IrGraph, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
    place_mip_chains(&mut root)?;
    let root = &root;
    let mut callees: Vec<&Callee> = Vec::new();
    for callee in root.callees() {
        // The nodes reaching one state share its initial value.
        if !callees.iter().any(|started| started.is_same(callee)) {
            callees.push(callee);
        }
    }
    let started: Vec<_> = callees.iter().map(|callee| callee.start(task)).collect();
    for compile in started {
        compile.await?;
    }
    let mut builder = ModuleBuilder::new();
    let (entry, warnings) = codegen_function(root, &mut builder)?;
    Ok((builder.finish(entry)?, warnings))
}

/// The function of one unit of a module being built, not added yet, and
/// what its callees compiled degraded: the functions it calls are linked
/// into `builder`.
fn codegen_function(
    graph: &IrGraph,
    builder: &mut ModuleBuilder,
) -> Result<(Function, Vec<Error>)> {
    // TODO(Slots) a scene with several outputs compiles to a function
    // returning them all, once something places one.
    let [output] = graph.outputs.as_slice() else {
        return Err(internal_error!(
            "a unit has one output, but the graph has {}",
            graph.outputs.len()
        ));
    };
    let mut codegen = Codegen {
        nodes: &graph.nodes,
        generated: HashMap::new(),
        out: Function::default(),
        builder,
        written_states: HashSet::new(),
        declared_states: HashMap::new(),
        placed_calls: HashSet::new(),
        warnings: Vec::new(),
    };
    // Every operation runs, referenced or not (a sink is never referenced),
    // in node order; an operand is added when first referenced.
    for (index, node) in graph.nodes.iter().enumerate() {
        if node.lowers_to() == LowersTo::Operation {
            codegen.resolve_node(NodeIndex(index))?;
        }
    }
    codegen.out.output = Some(FunctionOutput {
        from: codegen.resolve_pin_address(output.from)?,
        data_type: output.data_type.clone(),
    });
    codegen.verify_states_written()?;
    Ok((codegen.out, codegen.warnings))
}

/// How codegen lowers one kind of IR node into the function. Derived by
/// `#[data_node(op = OpX)]` for a node whose pins and config map field for
/// field onto its op; implemented in `lower.rs` for the nodes with logic of
/// their own and for the operands. Every `IrNode` variant's payload implements
/// it, so a new variant cannot be forgotten.
pub(crate) trait Lower {
    fn lowers_to(&self) -> LowersTo;

    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode>;
}

/// What a node lowers to, which says when it is lowered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LowersTo {
    /// Run whether or not something reads it, in node order.
    Operation,
    /// Added when first referenced.
    Operand,
}

/// The state of one unit's codegen.
pub(crate) struct Codegen<'a> {
    /// The unit's nodes, addressed by `NodeIndex`.
    nodes: &'a [IrNode],
    /// What each node already lowered to: a producer feeding several
    /// consumers lowers once.
    generated: HashMap<NodeIndex, GeneratedNode>,
    out: Function,
    /// Where the functions this unit calls are linked.
    builder: &'a mut ModuleBuilder,
    /// What the callees it links compiled degraded.
    warnings: Vec<Error>,
    /// The states a `StateWrite` of the unit writes: each has one writer.
    written_states: HashSet<StateId>,
    /// The spec each state was declared with, which every other node
    /// reaching it must share.
    declared_states: HashMap<StateId, StateSpecDyn>,
    /// The nodes that placed the unit's calls: each places one, which its
    /// callee's state is kept under.
    placed_calls: HashSet<AuthoredId>,
}

/// What an IR node lowered to. An operation's outputs are indexed on its one
/// op; anything else is a single operand used as is. See
/// `125-Multi-Output Operations.md`.
#[derive(Clone, Copy)]
pub(crate) enum GeneratedNode {
    Operation(OpIndex),
    Operand(Operand),
}

impl Codegen<'_> {
    /// Appends `operation` to the function's execution list.
    pub(crate) fn add_operation(&mut self, operation: Operation) -> GeneratedNode {
        GeneratedNode::Operation(self.out.add_operation(operation))
    }

    /// The function's parameter `index`, which the caller passes as a
    /// `data_type`, playing `role`. Errors when two nodes read it as two.
    fn parameter(
        &mut self,
        index: usize,
        data_type: &DataType,
        role: Option<&Role>,
    ) -> Result<GeneratedNode> {
        let read = Parameter {
            data_type: data_type.clone(),
            role: role.cloned(),
        };
        match self.out.parameters.get(&index) {
            Some(declared) if *declared != read => Err(internal_error!(
                "the parameter {index} is read as {declared:?} and as {read:?}"
            )),
            Some(_) => Ok(GeneratedNode::Operand(Operand::Parameter(index))),
            None => {
                self.out.parameters.insert(index, read);
                Ok(GeneratedNode::Operand(Operand::Parameter(index)))
            }
        }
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
    fn lower_untyped_pin<K: PinKind>(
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
        self.resolve_pin_address(from)
    }

    fn resolve_pin_address(&mut self, pin: OutputPinAddress) -> Result<Operand> {
        match self.resolve_node(pin.node)? {
            GeneratedNode::Operation(op) => Ok(Operand::Op {
                op,
                output: pin.output,
            }),
            GeneratedNode::Operand(operand) => {
                if pin.output != 0 {
                    return Err(internal_error!(
                        "an operand is addressed at output {}",
                        pin.output
                    ));
                }
                Ok(operand)
            }
        }
    }

    /// The node at `index`, lowered the first time it is asked for. This is
    /// where the operation/operand distinction is (re)introduced - the IR has
    /// none. See `91-IrNode Unification.md`.
    fn resolve_node(&mut self, index: NodeIndex) -> Result<GeneratedNode> {
        if let Some(generated) = self.generated.get(&index) {
            return Ok(*generated);
        }
        let nodes = self.nodes;
        let node = nodes
            .get(index.0)
            .with_internal_context(|| format!("no node at {index:?}"))?;
        let generated = node.lower(self)?;
        self.generated.insert(index, generated);
        Ok(generated)
    }

    /// Declares `state` on the function, its initial generator linked as a
    /// function of the module - like a Switcher scene. Every node reaching
    /// a state declares it, so they must agree: on its type and depth, and
    /// on its initial value by sharing it (one `StateSpec`, cloned).
    fn declare_state(&mut self, state: &StateSpecDyn) -> Result<()> {
        let Some(declared) = self.declared_states.get(&state.id) else {
            let initial = self.link_body(&state.initial)?;
            self.out.states.insert(
                state.id,
                StateDeclaration {
                    data_type: state.data_type.clone(),
                    history_depth: state.history_depth,
                    initial,
                },
            );
            self.declared_states.insert(state.id, state.clone());
            return Ok(());
        };
        let agrees = declared.data_type == state.data_type
            && declared.history_depth == state.history_depth
            && declared.initial.is_same(&state.initial);
        // A disagreement is our bug, not the user's: a format names its states
        // uniquely within a function (an ISF declares one per TARGET), and a
        // scene is a function of its own.
        if !agrees {
            return Err(internal_error!(
                "two nodes declare the state {:?} differently: one holds {:?}, {} steps deep, the other {:?}, {} steps deep, or another initial value",
                state.id,
                declared.data_type,
                declared.history_depth,
                state.data_type,
                state.history_depth,
            ));
        }
        Ok(())
    }

    /// Every state the function declares is written in it: a read whose
    /// write is in another function - a body, or the graph calling it -
    /// would show its initial value forever. Only our code builds state
    /// nodes, so a miss is our bug.
    fn verify_states_written(&self) -> Result<()> {
        for id in self.out.states.keys() {
            if !self.written_states.contains(id) {
                return Err(internal_error!(
                    "the state {id:?} is read but never written in the same graph: it would always show its initial value"
                ));
            }
        }
        Ok(())
    }

    /// A container's `role_inputs`, lowered, and for each of its `bodies`
    /// (in the order of its op's bodies, `Callees::body_of`) which of them
    /// fill its role parameters. A role a body reads that the container has
    /// no pin of is our bug: the container builds its pins from its bodies'
    /// (`forwarded_role_inputs`).
    fn forwarded_roles(
        &mut self,
        role_inputs: &[pin::InputPin<TypedAtConstruction>],
        bodies: &[&Callee],
    ) -> Result<ForwardedRoles> {
        let per_body = bodies
            .iter()
            .map(|callee| {
                callee
                    .body_roles()
                    .iter()
                    .map(|role| {
                        role_inputs
                            .iter()
                            .position(|input| input.plays(role))
                            .with_internal_context(|| {
                                format!("a container has no pin of the {role} role its body reads")
                            })
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let inputs = role_inputs
            .iter()
            .map(|input| self.lower_untyped_pin(input))
            .collect::<Result<Vec<_>>>()?;
        Ok(ForwardedRoles { inputs, per_body })
    }

    /// Links the gated body `callee`, compiled already, and keeps its
    /// warnings: the id of the function the container calls.
    fn link_body(&mut self, callee: &Callee) -> Result<FunctionId> {
        let compiled = callee.compiled()?;
        self.warnings.extend(compiled.warnings.iter().cloned());
        Ok(self.builder.link(&compiled.module))
    }
}
