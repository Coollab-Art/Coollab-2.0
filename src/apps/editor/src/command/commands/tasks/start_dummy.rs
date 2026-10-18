use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::debug_options::DummyTask;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Start a dummy background task: it does no work, only takes time, in steps,
/// with a progress bar - something to try the task monitor, cancellation and
/// the `tasks.*` commands on. Answers the task's id.
#[derive(Deserialize, JsonSchema)]
#[serde(default)]
pub struct StartDummy {
    /// How long it takes, roughly.
    pub seconds: f32,
    /// Whether it fails at the end, with an internal error: what exercises
    /// the bug-report toast.
    pub fail: bool,
}

#[allow(clippy::derivable_impls)]
impl Default for StartDummy {
    fn default() -> Self {
        Self {
            seconds: 3.0,
            fail: false,
        }
    }
}

impl Command for StartDummy {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let handle = ctx.tasks.spawn(DummyTask {
            seconds: self.seconds,
            fail: self.fail,
        })?;
        // Watched in the monitor rather than tied to this command's answer:
        // it is `WhenUnwanted::Continue`, so dropping the handle leaves it running.
        Ok(CommandOutput::Json(json!({ "task": handle.id().0 })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Start a dummy task".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StartDummy {
    const RISK: Risk = Risk::NonDestructive;
}
