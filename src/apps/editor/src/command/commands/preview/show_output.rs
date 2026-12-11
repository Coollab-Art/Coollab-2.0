use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::output_ui_nodes;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Pick which Output node of the scene on the canvas the preview shows, of
/// a scene of several; until one is picked, it shows the first by label.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowOutput {
    /// The output's id, as the scene's Output node declares it.
    pub output: SlotId,
}

impl Command for ShowOutput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.node_graph.pick_output(self.output);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let output = &self.output;
        let outputs = ctx
            .node_graph
            .shown_graph(ctx.document)
            .map(output_ui_nodes)
            .unwrap_or_default();
        if outputs.iter().any(|shown| shown.id == *output) {
            Availability::Available
        } else {
            Availability::unavailable(format!(
                "the scene shown has no Output node declaring '{output}'"
            ))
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
