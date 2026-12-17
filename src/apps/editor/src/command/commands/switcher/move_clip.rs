use super::{switcher_of_clip, verify_cell};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, GridCell, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move a clip to another cell of its Switcher, of any layer: a clip the cell holds takes its
/// place, the two swapped.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveClip {
    pub clip: NodeId,
    pub to: GridCell,
}

impl Command for MoveClip {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let edits = move_or_swap_edits(ctx, self.clip, self.to)?;
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        Availability::from(&move_or_swap_edits(ctx, self.clip, self.to))
    }

    fn display_name(&self) -> String {
        "Move a clip".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveClip {
    const RISK: Risk = Risk::Undoable;
}

/// The edits moving `clip` to `to`, and what `to` holds to the clip's cell.
fn move_or_swap_edits(ctx: &CommandContext, clip: NodeId, to: GridCell) -> Result<Vec<Edit>> {
    let (_, switcher, projected) = switcher_of_clip(ctx, clip)?;
    verify_cell(switcher, to)?;
    let from = projected.cell;
    let swapped = (switcher.clips_in(to))
        .filter(|(held, _)| *held != clip)
        .map(|(held, _)| Edit::MoveClip { id: held, to: from });
    Ok(std::iter::once(Edit::MoveClip { id: clip, to })
        .chain(swapped)
        .collect())
}
