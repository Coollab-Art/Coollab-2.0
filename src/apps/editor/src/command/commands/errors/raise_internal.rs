use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Fails with an internal error, as a bug of ours would: to try what the
/// user then sees - the toast, its "Please report this bug" block, sending
/// the report.
#[derive(Default, Deserialize, JsonSchema)]
pub struct RaiseInternal;

impl Command for RaiseInternal {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(internal_error!(
            "a pretend bug, raised from the Debug menu to try how bugs are reported"
        ))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Raise an internal error".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RaiseInternal {
    const RISK: Risk = Risk::ReadOnly;
}
