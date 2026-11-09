//! Generates the `Module` the runtime runs from one unit's `IrGraph`: the
//! unit's flat, executable `Function`, and the functions it calls. Each IR
//! node lowers to a `GeneratedNode` (`Lower`) - an operation appended to the
//! ordered execution list, or a source added to the resolved-on-reference
//! pool - and a graph input becomes the function's *parameter*
//! (`Source::GraphInput`). A **gated container** (a switcher scene, a state's
//! initial value, a `PerChannel` body) holds an unexpanded node and is a
//! separate compilation unit, a function of the module it calls
//! (`compile_unit`). An unplugged pin is a codegen error. See
//! `85-IrGraph and OpList.md` and `222-Flat Module.md`.

mod bindings;
mod lower;
#[cfg(test)]
mod tests;

use super::*;
use crate::compile::compile_unit;
use crate::data_graph::ErasedDataNode;
use runtime::operations::AuthoredId;
// The generated, thin pin - not the compiler's fat `pin::InputPin` (see
// `116-Ir Prefix and Pin Type Naming.md`).
use runtime::operations::input_pin::{InputPin, UntypedInputPin};
use std::collections::btree_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use utils::{OptionExt, Result, internal_error};

/// Codegens an expanded root graph into a module whose entry it is; its first
/// output is the entry's output.
pub fn codegen(root: &IrGraph) -> Result<Module> {
    let mut builder = ModuleBuilder::new();
    let entry = codegen_function(root, &mut builder)?;
    builder.finish(entry)
}

/// The function of one unit of a module being built, not added yet: the
/// functions it calls are added to `builder`.
pub(crate) fn codegen_function(graph: &IrGraph, builder: &mut ModuleBuilder) -> Result<Function> {
    let output = graph
        .outputs
        .first()
        .internal_context("the graph has no output")?;
    let mut codegen = Codegen {
        nodes: &graph.nodes,
        generated: HashMap::new(),
        out: Function::default(),
        builder,
        written_states: HashSet::new(),
        state_initials: HashMap::new(),
        placed_calls: HashSet::new(),
    };
    // Every operation runs, referenced or not (a sink is never referenced),
    // in node order; a source is added when first referenced.
    for (index, node) in graph.nodes.iter().enumerate() {
        if node.is_operation() {
            codegen.resolve_node(NodeIndex(index))?;
        }
    }
    codegen.out.output = Some(FunctionOutput {
        from: codegen.resolve_pin_address(output.from)?,
        data_type: output.data_type.clone(),
    });
    codegen.verify_states_written()?;
    Ok(codegen.out)
}

/// How codegen lowers one kind of IR node into the function. Derived by
/// `#[data_node(op = OpX)]` for a node whose pins and config map field for
/// field onto its op; implemented in `lower.rs` for the nodes with logic of
/// their own and for the sources. Every `IrNode` variant's payload implements
/// it, so a new variant cannot be forgotten.
pub(crate) trait Lower {
    /// Whether the node lowers to an operation, run whether or not something
    /// reads it; otherwise to a source, added when first referenced.
    const IS_OPERATION: bool;

    fn lower(&self, codegen: &mut Codegen<'_>) -> Result<GeneratedNode>;

    /// `IS_OPERATION`, reachable through a reference to the node.
    fn is_operation(&self) -> bool {
        Self::IS_OPERATION
    }
}

/// The state of one unit's codegen.
pub(crate) struct Codegen<'a> {
    /// The unit's nodes, addressed by `NodeIndex`.
    nodes: &'a [IrNode],
    /// What each node already lowered to: a producer feeding several
    /// consumers lowers once.
    generated: HashMap<NodeIndex, GeneratedNode>,
    out: Function,
    /// Where the functions this unit calls go.
    builder: &'a mut ModuleBuilder,
    /// The states a `StateWrite` of the unit writes: each has one writer.
    written_states: HashSet<StateId>,
    /// The initial value each declared state was compiled from, so a node
    /// sharing it needs no recompile to be compared.
    state_initials: HashMap<StateId, Arc<dyn ErasedDataNode>>,
    /// The nodes that placed the unit's calls: each places one, which its
    /// callee's state is kept under.
    placed_calls: HashSet<AuthoredId>,
}

/// What an IR node lowered to. An operation's outputs are indexed on its one
/// op; a source is a single ref used as is. See `125-Multi-Output Operations.md`.
#[derive(Clone, Copy)]
pub(crate) enum GeneratedNode {
    Operation(OpIndex),
    Source(SourceIndex),
}

impl Codegen<'_> {
    /// Appends `operation` to the function's execution list.
    pub(crate) fn add_operation(&mut self, operation: Operation) -> GeneratedNode {
        GeneratedNode::Operation(self.out.add_operation(operation))
    }

    fn add_source(&mut self, source: Source) -> GeneratedNode {
        GeneratedNode::Source(self.out.add_source(source))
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
    fn resolve_pin(&mut self, pin: &dyn InputPinView) -> Result<OutputPinRef> {
        let from = pin
            .from()
            .with_internal_context(|| format!("input pin '{}' is unplugged", pin.name()))?;
        self.resolve_pin_address(from)
    }

    fn resolve_pin_address(&mut self, pin: OutputPinAddress) -> Result<OutputPinRef> {
        match self.resolve_node(pin.node)? {
            GeneratedNode::Operation(op) => Ok(OutputPinRef::Operation {
                op,
                output: pin.output,
            }),
            GeneratedNode::Source(source) => {
                if pin.output != 0 {
                    return Err(internal_error!(
                        "a source is addressed at output {}",
                        pin.output
                    ));
                }
                Ok(OutputPinRef::Source(source))
            }
        }
    }

    /// The node at `index`, lowered the first time it is asked for. This is
    /// where the operation/source distinction is (re)introduced - the IR has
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

    /// Declares `state` on the function, its initial generator compiled into
    /// a function of the module - like a Switcher scene. Every node reaching
    /// a state declares it, so they must agree.
    fn declare_state(&mut self, state: &StateSpecDyn) -> Result<()> {
        let declared = match self.out.states.entry(state.id) {
            Entry::Vacant(entry) => {
                entry.insert(StateDeclaration {
                    data_type: state.data_type.clone(),
                    history_depth: state.history_depth,
                    initial: compile_initial(state, self.builder)?,
                });
                self.state_initials
                    .insert(state.id, Arc::clone(&state.initial));
                return Ok(());
            }
            Entry::Occupied(entry) => entry.get().clone(),
        };
        let agrees = declared.data_type == state.data_type
            && declared.history_depth == state.history_depth
            && self.has_initial(state, declared.initial)?;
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

    /// Whether `state`'s initial value is the declared one: the same node
    /// when both come from one spec, otherwise compiled to tell (a function's
    /// id is what tells two initials apart).
    fn has_initial(&mut self, state: &StateSpecDyn, declared: FunctionId) -> Result<bool> {
        let shares_the_node = self
            .state_initials
            .get(&state.id)
            .is_some_and(|initial| Arc::ptr_eq(initial, &state.initial));
        if shares_the_node {
            return Ok(true);
        }
        Ok(compile_initial(state, self.builder)? == declared)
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
}

/// `state`'s initial value, a generator returning its data type, compiled.
fn compile_initial(state: &StateSpecDyn, builder: &mut ModuleBuilder) -> Result<FunctionId> {
    compile_unit(
        state.initial.as_ref(),
        &[],
        std::slice::from_ref(&state.data_type),
        builder,
    )
}
