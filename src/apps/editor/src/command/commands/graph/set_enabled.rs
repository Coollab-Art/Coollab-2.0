use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use coollab_formats::TableUse;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Enable or disable a rule, a "Particles from Table" or a "Spawn from Table"
/// node, or a particle scene placed in another (a pack): a disabled one is
/// left out of its particle system, kept with its wiring. Enabling one turns
/// off what conflicts with it - the other rules' toggles of what it sets, the
/// population beside a spawner, a "Spawn from Table" or a kill rule, those
/// beside the population - and says so.
#[derive(Deserialize, JsonSchema)]
pub struct SetEnabled {
    pub node: NodeId,
    pub enabled: bool,
}

impl Command for SetEnabled {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetEnabled {
            id: self.node,
            enabled: self.enabled,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return super::require_nodes(ctx, [&self.node]);
        };
        if !node.payload.may_be_disabled() {
            return Availability::Unavailable {
                reason: format!(
                    "node {} is neither a rule, '{}', '{}' nor a particle scene placed in another: only those can be disabled for now",
                    self.node,
                    TableUse::Population.name(),
                    TableUse::Spawner.name(),
                ),
            };
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        match self.enabled {
            true => "Enable the node".to_owned(),
            false => "Disable the node".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetEnabled {
    const RISK: Risk = Risk::Undoable;
}
