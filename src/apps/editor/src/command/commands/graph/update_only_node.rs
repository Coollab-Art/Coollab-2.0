use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::AuthoredId;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Bring one node to the newer version of what it runs - a library entry, or a file it was
/// imported from, or a default function its unwired inputs place - every other node running it
/// left as it is: the node gets copies of its own of what changes. Only for a node sharing what is
/// outdated with others: one alone takes `graph.update_all_nodes`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateOnlyNode {
    pub node: AuthoredId,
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
            let Some(update) = ctx.origins.updates.get(&outdated) else {
                continue;
            };
            let version = ctx.origins.new_version(update, ctx.library)?;
            let edits =
                (ctx.document).update_only_edits(self.node, outdated, version, ctx.library)?;
            for edit in edits {
                ctx.apply(edit)?;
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
        if !ctx.document.shares_outdated(self.node, &outdated) {
            return Availability::unavailable(format!(
                "node {} is the only one running what it runs: update it for every node",
                self.node
            ));
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Update only this one".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateOnlyNode {
    const RISK: Risk = Risk::Undoable;
}
