use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use compiler::particles::ParticleFilter;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set which particles a rule's stages run on, a renderer draws, or a particle scene placed in
/// another (a pack) runs its rules on and draws: those of one of the `sources` - the "Particles
/// from Table", "Spawn from Table" or spawner rule nodes of its particle scene, or a pack holding
/// any, counting as all of them, none for every source - for which the `condition` holds, a WGSL boolean
/// expression over the particle's roles (`age > 2.0 && position.y < 0.0`) and the columns its
/// "Spawn from Table" nodes copy into their particles, by their name, none for always. A
/// rule's stage skipped for a particle writes nothing: a force adds nothing, an Init leaves the
/// attribute as it was.
#[derive(Deserialize, JsonSchema)]
pub struct SetFilter {
    pub node: NodeId,
    #[serde(default)]
    pub sources: Vec<NodeId>,
    #[serde(default)]
    pub condition: Option<String>,
}

impl Command for SetFilter {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // An empty condition is none: a field cleared.
        let condition = (self.condition)
            .map(|condition| condition.trim().to_owned())
            .filter(|condition| !condition.is_empty());
        ctx.apply(Edit::SetFilter {
            id: self.node,
            filter: ParticleFilter {
                sources: self.sources,
                condition,
            },
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return super::require_nodes(ctx, [&self.node]);
        }
        if !ctx.document.takes_a_filter(self.node) {
            return Availability::Unavailable {
                reason: format!(
                    "node {} is neither a rule, a renderer nor a pack of a particle scene, or is a spawner, which has no particle to test yet: select a rule that spawns nothing, a renderer or a pack, of a particle scene",
                    self.node
                ),
            };
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Set the node's filter".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetFilter {
    const RISK: Risk = Risk::Undoable;
}
