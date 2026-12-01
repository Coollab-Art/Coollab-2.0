use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Give one node copies of its own of what it runs, which no other node runs, at the newer
/// version of what they came from - a library entry, or a file it was imported from, or a default
/// function its unwired inputs place - when there is one: every other node running them is left
/// as it is. Only for a node sharing what it runs with others: one alone takes
/// `graph.update_all_nodes`, or `scene.set_follows_origin`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateOnlyNode {
    pub node: NodeId,
    /// Whether the copies of its own then take each newer version at once, from now on, the
    /// others' not. Offered even when nothing it runs has a newer version yet.
    pub always: bool,
}

impl Command for UpdateOnlyNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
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
        // What it places may be shared still: a copy nothing outdated split, or the new version
        // another node took alone before it.
        for edit in (ctx.document).own_copies_edits(self.node, self.always)? {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return super::require_nodes(ctx, [&self.node]);
        }
        let outdated = (ctx.document).outdated_entries_used_by(self.node, &ctx.origins.updates);
        if outdated.is_empty() && !self.always {
            return Availability::unavailable(format!(
                "node {} runs the newest version of everything it came from",
                self.node
            ));
        }
        if !ctx.document.shares_copies(self.node, &outdated) {
            let instead = if self.always {
                "make it follow what it came from"
            } else {
                "update it for every node"
            };
            return Availability::unavailable(format!(
                "node {} is the only one running what it runs: {instead}",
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
