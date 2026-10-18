use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::ui_tree::WidgetQuery;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Click a widget as the user would: a menu, a button, a checkbox, a tab.
/// The widget then issues its own commands, so undo and `GET /events` see
/// them as if it had been clicked by hand. Answered once a frame has run
/// with the click, so a `window.ui_tree` or a `window.screenshot` sent
/// afterwards shows its effect. Reaches only the widgets `window.ui_tree`
/// describes, and only clicks: no hover, no drag - the node canvas is driven
/// with the `graph.*` and `canvas.*` commands.
#[derive(Deserialize, JsonSchema)]
pub struct Click {
    pub widget: WidgetQuery,
}

impl Command for Click {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let what = self.display_name();
        ctx.defer_click(&what, self.widget)
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Click a widget".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

// Not `Document`, although the click may well change it: those changes are
// the commands the widget issues, each its own undo entry.
impl StaticRisk for Click {
    const RISK: Risk = Risk::NonDestructive;
}
