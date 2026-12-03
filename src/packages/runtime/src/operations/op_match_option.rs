use crate::jobs::Placeholder;
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Calls `some` with the value `option` holds, or `none` with nothing when
/// it holds none: what a missing value (a file not picked yet, nothing read
/// back yet) does is code of the graph, not a convention of the ops reading
/// it. Its output is the callee's, which the callee keeps.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMatchOption {
    /// A `DtyOption` of `some`'s one parameter, by its parts: one, or a
    /// Bundle's, each holding a value or all none together (a Table read
    /// back, every column of one readback).
    pub option: Vec<UntypedInputPin>,
    #[callee]
    pub some: DataFunctionId,
    #[callee]
    pub none: DataFunctionId,
    /// What a `Live` pull shows while the option is pending, before either
    /// case runs: the one of its output's type (`Placeholder::of_data_type`).
    pub placeholder_while_pending: Option<Placeholder>,
    #[input_pins]
    pub roles: ForwardedRoles,
}

impl OpMatchOption {
    pub(crate) const SOME_CALLEE: CallIndex = CallIndex::Fixed(0);
    pub(crate) const NONE_CALLEE: CallIndex = CallIndex::Fixed(1);
}

impl OpMatchOption {
    /// The case the option takes: `some` with the value it holds, or `none`.
    fn plan(&self, ctx: &PlanContext<'_>) -> Result<CallPlan> {
        let mut values = Vec::with_capacity(self.option.len());
        for part in &self.option {
            match ctx.resolve_data(part.from)? {
                // Keyed by the option holding it, which holds nothing else.
                Data::Option(Some(value)) => values.push(KeyedData {
                    key: ctx.input_key(part.from)?,
                    data: *value,
                }),
                Data::Option(None) => {}
                other => {
                    return Err(internal_error!(
                        "a match on an option was fed {other:?} (compiler bug)"
                    ));
                }
            }
        }
        let (callee, arguments) = if values.is_empty() {
            (Self::NONE_CALLEE, Vec::new())
        } else if values.len() == self.option.len() {
            let arguments = values.into_iter().map(PlannedArgument::Data).collect();
            (Self::SOME_CALLEE, arguments)
        } else {
            // One readback fills every part at once; parts read back by
            // several could land apart.
            return Err(unsupported_error!(
                "matching an option of a Bundle whose parts did not all land together ({} of its {} hold a value): its parts are matched as one readback fills them, all at once",
                values.len(),
                self.option.len()
            ));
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
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| op.placeholder_while_pending.clone(),
        keying: Keying::Plan(Planner {
            // `SOME_CALLEE` then `NONE_CALLEE`.
            callees: |op, _| Ok(Callees::Fixed(vec![op.some, op.none])),
            argument_pins: |_| Vec::new(),
            forwarded_roles: |op| Some(&op.roles),
            reads_state: false,
            state_change: |_| PlanStateChange::Nothing,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
