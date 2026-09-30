use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Mutates, StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The editor's UI as a tree of widgets, as the next frame draws it - the
/// description screen readers get. Each widget has a `role` (`Button`,
/// `CheckBox`, ...), its `label` or `value`, whether it is `toggled`,
/// `disabled` or `clickable`, and its `bounds` in points (`[x0, y0, x1, y1]`
/// from the window's top-left). Read it to find what `window.click` can
/// click. Layout containers that say nothing are left out, and the node
/// canvas and the preview are not described: use `document.dump` for the
/// graph.
#[derive(Deserialize, JsonSchema)]
pub struct UiTree;

impl Command for UiTree {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandCompletion::Pending(ctx.defer_ui_tree_describe()))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Describe the UI".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for UiTree {
    const MUTATES: Mutates = Mutates::Nothing;
}
