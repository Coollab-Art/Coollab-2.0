//! The order rules run in within a stage: a rule reading an attribute after every rule writing it,
//! ties broken by instance id so the order is deterministic.

use super::AttributeKey;
use runtime::UiNodePath;
use std::collections::{BTreeSet, HashMap, HashSet};
use utils::{Error, Result, user_error};

/// What one rule reads and writes in one stage.
pub(super) struct RuleAccess {
    pub id: UiNodePath,
    pub reads: HashSet<AttributeKey>,
    pub writes: HashSet<AttributeKey>,
}

/// `accesses` sorted so that each writer of an attribute comes before the rules reading it. A
/// rule that also writes what it reads composes with the attribute's other writers rather than
/// consuming them (two constraints on `position`, two rules multiplying `radius` by what it
/// was): it waits for no one on that attribute. A cycle is a user error, each rule left
/// unordered attached.
pub(super) fn order_by_reads_and_writes(accesses: &[RuleAccess]) -> Result<Vec<UiNodePath>> {
    let mut waits_for: HashMap<UiNodePath, BTreeSet<UiNodePath>> = HashMap::new();
    for reader in accesses {
        let consumed: HashSet<&AttributeKey> = reader.reads.difference(&reader.writes).collect();
        let writers = (accesses.iter())
            .filter(|writer| writer.id != reader.id)
            .filter(|writer| writer.writes.iter().any(|key| consumed.contains(key)))
            .map(|writer| writer.id.clone());
        waits_for.insert(reader.id.clone(), writers.collect());
    }
    let mut ordered = Vec::new();
    let mut remaining: BTreeSet<UiNodePath> =
        accesses.iter().map(|access| access.id.clone()).collect();
    while let Some(next) = (remaining.iter())
        .find(|id| {
            (waits_for.get(*id))
                .is_none_or(|writers| writers.iter().all(|writer| !remaining.contains(writer)))
        })
        .cloned()
    {
        remaining.remove(&next);
        ordered.push(next);
    }
    if !remaining.is_empty() {
        let error = user_error!("some rules each read what another of them writes")
            .fix("turn off one of the attributes they write, or remove one of them");
        return Err(remaining.into_iter().fold(error, Error::attach));
    }
    Ok(ordered)
}
