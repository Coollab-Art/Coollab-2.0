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
    /// What taking `none` degrades, said as a warning.
    pub none_warning: Option<NoneWarning>,
    /// What a `Live` pull shows while the option is pending, before either
    /// case runs: the one of its output's type (`Placeholder::of_data_type`).
    pub placeholder_while_pending: Option<Placeholder>,
}

/// A user warning: what is missing, and what to do about it.
#[derive(Debug, Clone, Hash)]
pub struct NoneWarning {
    pub headline: String,
    pub fix: String,
}

impl OpMatchOption {
    pub(crate) const SOME_SLOT: usize = 0;
    pub(crate) const NONE_SLOT: usize = 1;

    /// The function each call slot runs, `SOME_SLOT` then `NONE_SLOT`.
    pub(crate) fn slot_functions(&self) -> Vec<FunctionId> {
        vec![self.some, self.none]
    }
}

impl Execute for OpMatchOption {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let outcome = match ctx.resolve_data(self.option.from)? {
            Data::Option(Some(value)) => {
                // Keyed by the option holding it, which holds nothing else.
                let argument = KeyedData {
                    key: ctx.input_key(self.option.from)?,
                    data: *value,
                };
                ctx.call(Self::SOME_SLOT, &[argument])?
            }
            Data::Option(None) => {
                if let Some(warning) = &self.none_warning {
                    ctx.warn(user_error!("{}", warning.headline).fix(warning.fix.clone()));
                }
                ctx.call(Self::NONE_SLOT, &[])?
            }
            other => {
                return Err(internal_error!(
                    "a match on an option was fed {other:?} (compiler bug)"
                ));
            }
        };
        let CallOutcome::Output(output) = outcome else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![output.data]))
    }
}

impl OpTraits for OpMatchOption {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: true,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |op| op.placeholder_while_pending,
        key_kind: |_| KeyKind::Pure,
        audio_input_duration: |_| None,
    };
}
