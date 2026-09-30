use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Mutates, StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The whole editor window as a PNG - nodes, menus, cards, buttons - showing
/// everything sent in earlier requests. Drawn by the editor itself, never
/// grabbed from the screen: it sees nothing outside Coollab, and works while
/// the window is covered or minimized.
#[derive(Deserialize, JsonSchema)]
pub struct Screenshot;

impl Command for Screenshot {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandCompletion::Pending(ctx.defer_window_capture()))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Screenshot the window".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Screenshot {
    const MUTATES: Mutates = Mutates::Nothing;
}
