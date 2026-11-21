use crate::jobs::Placeholder;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Calls `some` with the value `option` holds, or `none` with nothing when
/// it holds none: what a missing value (a file not picked yet) does is code
/// of the graph, not a convention of the ops reading it. Its output is the
/// callee's, which the callee keeps.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMatchOption {
    pub label: Option<String>,
    /// A `DtyOption` of `some`'s one parameter.
    pub option: UntypedInputPin,
    pub some: FunctionId,
    pub none: FunctionId,
    /// What a `Live` pull shows while the option is pending, before either
    /// case runs: the one of its output's type (`Placeholder::of_data_type`).
    pub placeholder_while_pending: Option<Placeholder>,
    pub roles: ForwardedRoles,
}

impl OpMatchOption {
    pub(crate) const SOME_CALLEE: CallIndex = CallIndex::Fixed(0);
    pub(crate) const NONE_CALLEE: CallIndex = CallIndex::Fixed(1);
}

impl OpMatchOption {
    /// The case the option takes: `some` with the value it holds, or `none`.
    fn plan(&self, ctx: &PlanContext<'_>) -> Result<CallPlan> {
        let (callee, arguments) = match ctx.resolve_data(self.option.from)? {
            Data::Option(Some(value)) => {
                // Keyed by the option holding it, which holds nothing else.
                let argument = KeyedData {
                    key: ctx.input_key(self.option.from)?,
                    data: *value,
                };
                (Self::SOME_CALLEE, vec![PlannedArgument::Data(argument)])
            }
            Data::Option(None) => (Self::NONE_CALLEE, Vec::new()),
            other => {
                return Err(internal_error!(
                    "a match on an option was fed {other:?} (compiler bug)"
                ));
            }
        };
        Ok(CallPlan::calls(
            Key::of(&callee),
            vec![PlannedCall::whole(callee, arguments)],
            Some(0),
        ))
    }
}

impl Execute for OpMatchOption {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ctx.make_output_call()?.into())
    }
}

impl OpTraits for OpMatchOption {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: true,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| op.placeholder_while_pending.clone(),
        config_key: |op, _| Ok(Key::of(op)),
        keying: Keying::Plan(Planner {
            // `SOME_CALLEE` then `NONE_CALLEE`.
            callees: |op, _| Ok(Callees::Fixed(vec![op.some, op.none])),
            argument_pins: |_| Vec::new(),
            forwarded_roles: |op| Some(&op.roles),
            reads_state: false,
            plan_changes_state: |_| false,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
