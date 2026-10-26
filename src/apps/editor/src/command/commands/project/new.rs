use super::switch_project;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::project::Switch;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Start a new, empty project. It has no folder of its own until it is saved
/// as one (`project.save_as`), but it is saved all along, like any other.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct New;

impl Command for New {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switch_project(ctx, Switch::New)
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "New project".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The project open until then is saved, and stays in the recent projects.
impl StaticRisk for New {
    const RISK: Risk = Risk::NonDestructive;
}
