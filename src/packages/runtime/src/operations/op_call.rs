use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// A node the user placed, by an identity that survives every edit: what a
/// call keeps its state under across a recompile (`CallPath`). Opaque - the
/// app derives it from its own node identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AuthoredId(pub u64);

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the module rather than pasted into
/// its caller. Its output is the callee's, which the callee keeps: a call
/// is never published itself (`ExecutionPlan`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCall {
    pub label: Option<String>,
    pub function: FunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
    /// The node that placed it, if one did: what its callee's state is kept
    /// under. Part of the function holding it, so two scenes of identical
    /// code placing calls by two different nodes stay two functions, but not
    /// of its configuration's key (`229-State Across Recompiles.md`).
    pub placed_by: Option<AuthoredId>,
}

impl OpCall {
    /// The call slot of the function it runs, its only one.
    pub(crate) const FUNCTION_SLOT: usize = 0;

    /// Not the node placing it: two placements of a scene with the same
    /// arguments compute the same output, and share it
    /// (`224-Scenes as Called Functions.md`).
    fn config_key(&self) -> Key {
        let OpCall {
            label,
            function,
            arguments,
            placed_by: _,
        } = self;
        Key::of(&(label, function, arguments))
    }

    /// Its one call, with the keys of its arguments.
    fn predicted_calls(&self, ctx: &KeyContext<'_>) -> Result<PredictedCalls> {
        let arguments = self
            .arguments
            .iter()
            .map(|argument| {
                ctx.inputs
                    .input_key(argument.from)
                    .map(PredictedArgument::Key)
            })
            .collect::<Result<_>>()?;
        Ok(PredictedCalls::Known(vec![PredictedCall {
            slot: Self::FUNCTION_SLOT,
            arguments,
        }]))
    }
}

impl Execute for OpCall {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let arguments = self
            .arguments
            .iter()
            .map(|argument| ctx.resolve_keyed(argument.from))
            .collect::<Result<Vec<_>>>()?;
        Ok(ctx.call(Self::FUNCTION_SLOT, &arguments)?.into())
    }
}

impl OpTraits for OpCall {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: true,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(op.config_key()),
        call_slots: |op, _| Ok(CallSlots::Fixed(vec![op.function])),
        predicted_calls: |op, _, ctx| op.predicted_calls(ctx),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two placements of one scene compute one output, but the functions
    /// placing it by two different nodes are two functions: each keeps its
    /// calls' states under its own nodes.
    #[test]
    fn the_node_placing_a_call_enters_the_function_id_but_not_the_op_key() {
        let mut functions = ModuleBuilder::new();
        let scene = functions.add(Function::default()).unwrap();
        let placed_by = |node| {
            Operation::Call(OpCall {
                label: None,
                function: scene,
                arguments: vec![],
                placed_by: Some(AuthoredId(node)),
            })
        };
        let any_function = Function::default();
        assert_eq!(
            placed_by(1).config_key(&any_function).unwrap(),
            placed_by(2).config_key(&any_function).unwrap()
        );
        let placing = |node| Function {
            operations: vec![placed_by(node)],
            ..Function::default()
        };
        assert_ne!(
            functions.add(placing(1)).unwrap(),
            functions.add(placing(2)).unwrap()
        );
    }
}
