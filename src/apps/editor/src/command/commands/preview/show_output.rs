use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::node_graph::output_ui_nodes;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Preview the output: show what the scene on the canvas outputs again,
/// rather than the node `preview.show_node` picked. A scene of several
/// outputs shows the one named, or the one picked last, or else the first
/// by label.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowOutput {
    /// The output's id, as the scene's Output node declares it.
    #[serde(default)]
    pub output: Option<String>,
}

impl Command for ShowOutput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let output = self.output.as_deref().map(SlotId::new).transpose()?;
        ctx.node_graph.preview_output(output);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(output) = &self.output else {
            return Availability::Available;
        };
        let outputs = ctx
            .node_graph
            .shown_graph(ctx.document)
            .map(output_ui_nodes)
            .unwrap_or_default();
        match outputs.iter().any(|shown| shown.id.as_str() == output) {
            true => Availability::Available,
            false => Availability::Unavailable {
                reason: format!("the scene shown has no Output node declaring '{output}'"),
            },
        }
    }

    fn display_name(&self) -> String {
        "Preview the output".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// What the preview shows is the editor's, not the project's.
impl StaticRisk for ShowOutput {
    const RISK: Risk = Risk::NonDestructive;
}
