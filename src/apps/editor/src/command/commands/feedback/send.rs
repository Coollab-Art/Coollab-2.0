use super::{draft_availability, report_parts};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::feedback::{Draft, FeedbackKind, SendReport};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Sends a bug report or feedback to Coollab's developers, over the
/// internet. A bug report carries this session's log (its header is the
/// system info) and, unless `attach_project` is false, the node graph.
/// Answers the report's id. An agent must first show its user what
/// `feedback.preview` returns, and send only once they agree.
#[derive(Deserialize, JsonSchema)]
pub struct Send {
    #[serde(flatten)]
    pub draft: Draft,
}

impl Command for Send {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let parts = report_parts(ctx, self.draft)?;
        let handle = ctx.tasks.spawn(SendReport {
            parts,
            endpoint: ctx.feedback.endpoint.clone(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        draft_availability(ctx, &self.draft)
    }

    fn display_name(&self) -> String {
        match self.draft.kind {
            FeedbackKind::Bug => "Send a bug report".to_owned(),
            FeedbackKind::Feedback => "Send feedback".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Nothing of the user's is lost - but it leaves the machine, which the
/// registry declares on its own (`outward_entry!`).
impl StaticRisk for Send {
    const RISK: Risk = Risk::NonDestructive;
}
