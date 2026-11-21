//! The order rules run in within a stage: a rule reading an attribute after every rule writing it,
//! ties broken by instance id so the order is deterministic.

use super::AttributeKey;
use runtime::NodeId;
use std::collections::{BTreeSet, HashMap, HashSet};
use utils::{Result, user_error};

/// One rule of a stage: what it reads and writes there.
pub(super) struct Step {
    pub id: NodeId,
    pub reads: HashSet<AttributeKey>,
    pub writes: HashSet<AttributeKey>,
}

/// `steps` sorted so that each writer of an attribute comes before its readers. A cycle is a user
/// error naming the rules caught in it.
pub(super) fn order(steps: &[Step]) -> Result<Vec<NodeId>> {
    let mut waits_for: HashMap<NodeId, BTreeSet<NodeId>> = HashMap::new();
    for reader in steps {
        let writers = (steps.iter())
            .filter(|writer| writer.id != reader.id)
            .filter(|writer| !writer.writes.is_disjoint(&reader.reads))
            .map(|writer| writer.id);
        waits_for.insert(reader.id, writers.collect());
    }
    let mut ordered = Vec::new();
    let mut remaining: BTreeSet<NodeId> = steps.iter().map(|step| step.id).collect();
    while let Some(next) = (remaining.iter())
        .find(|id| {
            (waits_for.get(*id))
                .is_none_or(|writers| writers.iter().all(|writer| !remaining.contains(writer)))
        })
        .copied()
    {
        remaining.remove(&next);
        ordered.push(next);
    }
    if !remaining.is_empty() {
        let names: Vec<String> = remaining.iter().map(|id| format!("`{id}`")).collect();
        return Err(user_error!(
            "the rules {} each read what another of them writes",
            names.join(", ")
        )
        .fix("turn off one of the attributes they write, or remove one of them"));
    }
    Ok(ordered)
}
