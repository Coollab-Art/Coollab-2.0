use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, PortableNodes as Nodes};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Nodes as the text `graph.copy` puts on the clipboard: the nodes, the
/// wires between them, the scenes they run and the files those use. Touches nothing, the
/// clipboard included - what to read nodes with, or to hand to `graph.paste`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortableNodes {
    pub nodes: BTreeSet<AuthoredId>,
}

impl Command for PortableNodes {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let text = Nodes::of(ctx.document, &self.nodes, project_folder(ctx)).to_clipboard_text()?;
        Ok(CommandOutput::Json(serde_json::Value::String(text)).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_some_nodes(ctx, &self.nodes)
    }

    fn display_name(&self) -> String {
        "Nodes as text".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for PortableNodes {
    const RISK: Risk = Risk::ReadOnly;
}
