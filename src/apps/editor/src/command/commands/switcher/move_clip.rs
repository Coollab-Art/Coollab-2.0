use super::{switcher_of_clip, verify_cell};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, GridCell, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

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
        let edits = moves(ctx, self.clip, self.to)?;
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        Availability::from(&moves(ctx, self.clip, self.to))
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
fn moves(ctx: &CommandContext, clip: NodeId, to: GridCell) -> Result<Vec<Edit>> {
    let (_, switcher) = switcher_of_clip(ctx, clip)?;
    verify_cell(switcher, to)?;
    let from = (switcher.clips().get(&clip))
        .internal_context("the clip of a Switcher has no cell")?
        .cell;
    let swapped = (switcher.clips_in(to))
        .filter(|(held, _)| *held != clip)
        .map(|(held, _)| Edit::MoveClip { id: held, to: from });
    Ok(std::iter::once(Edit::MoveClip { id: clip, to })
        .chain(swapped)
        .collect())
}
