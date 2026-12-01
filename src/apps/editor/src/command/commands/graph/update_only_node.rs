use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Bring one node to the newer version of what it runs - a library entry, or a file it was
/// imported from, or a default function its unwired inputs place - leaving every other node
/// running it as it is: the node gets copies of its own. Only for a node sharing what it runs
/// with others: one alone takes `graph.update_all_nodes`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateOnlyNode {
    pub node: NodeId,
    /// Whether the copies of its own then take each newer version at once, from now on, the
    /// others' not.
    pub always: bool,
}

impl Command for UpdateOnlyNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let runs_before = ctx
            .document
            .node(self.node)
            .map(|node| node.payload.entries());
        // Outermost first: updating what the node places resolves what that depends on anew, so
        // an outdated default under it needs no split of its own. Each split changes what the
        // node runs, so what is left is asked again.
        let mut done = BTreeSet::new();
        loop {
            let outdated = (ctx.document)
                .outdated_entries_used_by(self.node, &ctx.origins.updates)
                .into_iter()
                .find(|entry| !done.contains(entry));
            let Some(outdated) = outdated else {
                break;
            };
            done.insert(outdated);
            let Some(version) = ctx.origins.updates.get(&outdated).cloned() else {
                continue;
            };
            let edits =
                (ctx.document).update_only_edits(self.node, outdated, version, ctx.library)?;
            for edit in edits {
                ctx.apply(edit)?;
            }
        }
        if self.always {
            let runs_before = runs_before.unwrap_or_default();
            let its_own: Vec<_> = (ctx.document.node(self.node))
                .map(|node| node.payload.entries())
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| !runs_before.contains(entry))
                .collect();
            for scene in its_own {
                ctx.apply(Edit::SetFollowsOrigin {
                    scene,
                    follows: true,
                })?;
            }
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return super::require_nodes(ctx, [&self.node]);
        }
        let outdated = (ctx.document).outdated_entries_used_by(self.node, &ctx.origins.updates);
        if outdated.is_empty() {
            return Availability::unavailable(format!(
                "node {} runs the newest version of everything it came from",
                self.node
            ));
        }
        let using: BTreeSet<NodeId> = (outdated.iter())
            .flat_map(|entry| ctx.document.nodes_using(*entry))
            .collect();
        if using.len() <= 1 {
            return Availability::unavailable(format!(
                "node {} is the only one running what it runs: update it for every node",
                self.node
            ));
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        if self.always {
            "Always auto update only this one".to_owned()
        } else {
            "Update only this one".to_owned()
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateOnlyNode {
    const RISK: Risk = Risk::Undoable;
}
