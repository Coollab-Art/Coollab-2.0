use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// A node the user placed, by an identity that survives every edit: what a
/// call keeps its state under across a recompile (`CallPath`). Opaque - the
/// app derives it from its own node identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuthoredId(pub u64);

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the module rather than pasted into
/// its caller. Its output is the callee's, which the callee keeps: a call
/// is never published itself (`ExecutionPlan`).
#[derive(Debug, Clone, InputPins)]
pub struct OpCall {
    pub label: Option<String>,
    pub function: FunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
    /// The node that placed it, if one did: what its callee's state is kept
    /// under.
    pub placed_by: Option<AuthoredId>,
}

/// Not the node placing it: two placements of a scene with the same
/// arguments compute the same output, and share it
/// (`224-Scenes as Called Functions.md`). The function holding it hashes it instead, so two scenes
/// of identical code placing calls by two different nodes stay two functions
/// (`229-State Across Recompiles.md`).
impl std::hash::Hash for OpCall {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let OpCall {
            label,
            function,
            arguments,
            placed_by: _,
        } = self;
        label.hash(hasher);
        function.hash(hasher);
        arguments.hash(hasher);
    }
}

impl OpCall {
    /// The call slot of the function it runs, its only one.
    pub(crate) const FUNCTION_SLOT: usize = 0;
}

impl Execute for OpCall {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let arguments = self
            .arguments
            .iter()
            .map(|argument| {
                Ok(KeyedData {
                    key: ctx.input_key(argument.from)?,
                    data: ctx.resolve_data(argument.from)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // One callee per op: its call is slot 0.
        let CallOutcome::Output(output) = ctx.call(Self::FUNCTION_SLOT, &arguments)? else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![output.data]))
    }
}

impl OpTraits for OpCall {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: true,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Key;

    /// Two placements of one scene compute one output, but the functions
    /// placing it by two different nodes are two functions: each keeps its
    /// calls' states under its own nodes.
    #[test]
    fn the_node_placing_a_call_enters_the_function_id_but_not_the_op_key() {
        let mut functions = ModuleBuilder::new();
        let scene = functions.add(Function::default()).unwrap();
        let placed_by = |node| OpCall {
            label: None,
            function: scene,
            arguments: vec![],
            placed_by: Some(AuthoredId(node)),
        };
        assert_eq!(Key::of(&placed_by(1)), Key::of(&placed_by(2)));
        let placing = |node| Function {
            operations: vec![Operation::Call(placed_by(node))],
            ..Function::default()
        };
        assert_ne!(
            functions.add(placing(1)).unwrap(),
            functions.add(placing(2)).unwrap()
        );
    }
}
