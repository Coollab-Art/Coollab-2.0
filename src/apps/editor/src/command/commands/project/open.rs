use super::switch_project;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::project::{Switch, folder_of};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Open the project in a folder, in place of the one open now.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// The project's folder, or the `project.coollab` file in it.
    pub path: PathBuf,
}

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switch_project(ctx, Switch::Open(folder_of(&self.path)))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Open {}", utils::display_filename(&folder_of(&self.path)))
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The project open until then is saved, and stays in the recent projects.
impl StaticRisk for Open {
    const RISK: Risk = Risk::NonDestructive;
}
