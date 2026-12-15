use crate::command::commands::switcher::verify_free_cell;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{GridCell, SceneId};
use crate::node_graph::NodesMenuRequest;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the nodes menu to fill an empty cell of a Switcher, offering the scenes giving an image:
/// the one picked fills it (`switcher.fill_cell`).
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenForCell {
    pub scene: SceneId,
    pub cell: GridCell,
}

impl Command for OpenForCell {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_free_cell(ctx, self.scene, self.cell)?;
        *ctx.nodes_menu_request = Some(NodesMenuRequest::Cell {
            scene: self.scene,
            cell: self.cell,
        });
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match verify_free_cell(ctx, self.scene, self.cell) {
            Ok(()) => Availability::Available,
            Err(error) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        "Fill a cell...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It opens a menu, nothing of the project.
impl StaticRisk for OpenForCell {
    const RISK: Risk = Risk::NonDestructive;
}
