use super::switch_project;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::project::Switch;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Save the open project into a new folder, and keep working there. An
/// untitled project moves there; a project that had a folder stays in it as
/// it is, and the new one is a copy.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveAs {
    /// The folder to create. One that holds anything is refused.
    pub path: PathBuf,
}

impl Command for SaveAs {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switch_project(ctx, Switch::SaveAs(self.path))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_open_project(ctx)
    }

    fn display_name(&self) -> String {
        format!("Save as {}", utils::display_filename(&self.path))
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Writes only into a new folder, and what leaves the untitled one is
/// written first.
impl StaticRisk for SaveAs {
    const RISK: Risk = Risk::NonDestructive;
}
