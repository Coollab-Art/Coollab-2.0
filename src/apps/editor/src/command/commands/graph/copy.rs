use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, PortableNodes};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Put nodes on the clipboard, with the wires between them and the library
/// copies they run, so they can be pasted here, in another project, or in
/// another Coollab. The text is `graph.portable_nodes`'.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Copy {
    pub nodes: BTreeSet<AuthoredId>,
}

impl Command for Copy {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let text = PortableNodes::of(ctx.document, &self.nodes, project_folder(ctx))
            .to_clipboard_text()?;
        ctx.ui.ctx().copy_text(text);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_some_nodes(ctx, &self.nodes)
    }

    fn display_name(&self) -> String {
        "Copy".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only replaces what the clipboard held.
impl StaticRisk for Copy {
    const RISK: Risk = Risk::NonDestructive;
}
