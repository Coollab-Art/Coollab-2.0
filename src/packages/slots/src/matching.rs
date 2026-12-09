//! The one rule pairing what is wanted - a reader's parameters, the inputs of a scene called on
//! each row - with what takes it - a scene's inputs, a Table's columns: by role, then by type, the
//! best [`TypeRank`] first, never by name: a name is the user's, arbitrary, translated, renamed.
//! See `337-Arguments Chosen by the Reader.md`.

use crate::{Role, SubtypeReading, ValueType, relabels_as_is};
use std::cell::OnceCell;

/// How a candidate takes the type of what is wanted of it, best first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TypeRank {
    /// Of its ValueType. Also a function lifted into it or applied by the domain rule where the
    /// ValueTypes match, and any type that is no single leaf (a Bundle) which it takes.
    Same,
    /// A subtype kept as it is: an `Integer` into a `Number`.
    Subtype,
    /// Converted: a `Number` into a `Percentage`, or the reverse, read as is
    /// ([`relabels_as_is`]). Also a function applied by the domain rule giving values of no type
    /// its input relates to: a shape called at a Rotate's point.
    // TODO(Functions) any conversion a wire offers (a colour's lightness into a Number), once a
    // function's parameters are converted where it is called.
    Conversion,
    /// A subtype changing what the value means: a `Number` read as a grey `Color`, an `Opacity` as
    /// white.
    MeaningChanged,
}

impl TypeRank {
    pub(crate) const BEST_FIRST: [TypeRank; 4] = [
        TypeRank::Same,
        TypeRank::Subtype,
        TypeRank::Conversion,
        TypeRank::MeaningChanged,
    ];

    /// How a candidate of `own` takes a value of `passed`; `None` where it takes none.
    pub(crate) fn between(own: ValueType, passed: ValueType) -> Option<TypeRank> {
        if own == passed {
            return Some(TypeRank::Same);
        }
        match passed.subtype_reading(own) {
            Some(SubtypeReading::Kept) => Some(TypeRank::Subtype),
            Some(SubtypeReading::Grey | SubtypeReading::WhiteAtAlpha) => {
                Some(TypeRank::MeaningChanged)
            }
            None => relabels_as_is(own, passed).then_some(TypeRank::Conversion),
        }
    }
}

/// How several candidates taking the same wanted items at one rank are told apart.
pub(crate) enum Ties<'a, E> {
    /// By the candidates' order, which the caller chooses: a scene's main inputs first, then its
    /// declaration order.
    InOrder,
    /// Refused, by the error built from the wanted items and the candidates tied: the user tells
    /// them apart by giving the extra candidates roles. A candidate playing a role no wanted item
    /// claimed is taken only after those playing none, at each rank.
    Refused(&'a dyn Fn(&[usize], &[usize]) -> E),
}

/// The candidate each wanted item is matched with, by index, in their order; `None` for one no
/// candidate takes. Per wanted item: the candidate playing its role - `mistyped(wanted,
/// candidate)` where it takes its type at none of `ranks`; else a candidate taking its type at
/// the best of `ranks` (`rank_of(wanted, candidate)`), each rank claiming candidates for every
/// wanted item before the next, the wanted items taking the same candidates paired with them in
/// order, more candidates than them a tie ([`Ties`]). Each candidate is taken once, and
/// `rank_of` asked at most once per pair, only for the pairs a role leaves to the types.
pub(crate) fn match_by_role_then_rank<E>(
    wanted_roles: &[Option<&Role>],
    candidate_roles: &[Option<&Role>],
    rank_of: impl Fn(usize, usize) -> Option<TypeRank>,
    ranks: &[TypeRank],
    ties: Ties<E>,
    mistyped: impl Fn(usize, usize) -> E,
) -> Result<Vec<Option<usize>>, E> {
    let candidates = 0..candidate_roles.len();
    // `rank(wanted, candidate)`, computed once, when first asked: ranking a scene's input binds
    // the scene.
    let known_ranks: Vec<Vec<OnceCell<Option<TypeRank>>>> = (0..wanted_roles.len())
        .map(|_| candidates.clone().map(|_| OnceCell::new()).collect())
        .collect();
    let rank =
        |wanted: usize, at: usize| *known_ranks[wanted][at].get_or_init(|| rank_of(wanted, at));
    let mut matched: Vec<Option<usize>> = vec![None; wanted_roles.len()];
    for (wanted, role) in wanted_roles.iter().enumerate() {
        let Some(role) = role else {
            continue;
        };
        let found = (candidates.clone())
            .find(|&at| !matched.contains(&Some(at)) && candidate_roles[at] == Some(*role));
        let Some(at) = found else {
            continue;
        };
        if !rank(wanted, at).is_some_and(|rank| ranks.contains(&rank)) {
            return Err(mistyped(wanted, at));
        }
        matched[wanted] = Some(at);
    }
    // Whether a candidate is taken at a step by type: every one in order, or those playing no
    // role first.
    let steps: &[Option<bool>] = match ties {
        Ties::InOrder => &[None],
        Ties::Refused(_) => &[Some(false), Some(true)],
    };
    for &rank_wanted in ranks {
        for &plays_a_role in steps {
            let found_for = |wanted: usize, matched: &[Option<usize>]| -> Vec<usize> {
                (candidates.clone())
                    .filter(|&at| {
                        !matched.contains(&Some(at))
                            && plays_a_role
                                .is_none_or(|plays| candidate_roles[at].is_some() == plays)
                            && rank(wanted, at) == Some(rank_wanted)
                    })
                    .collect()
            };
            for wanted in 0..wanted_roles.len() {
                if matched[wanted].is_some() {
                    continue;
                }
                let found = found_for(wanted, &matched);
                if found.is_empty() {
                    continue;
                }
                let group: Vec<usize> = (wanted..wanted_roles.len())
                    .filter(|&other| {
                        matched[other].is_none() && found_for(other, &matched) == found
                    })
                    .collect();
                if let Ties::Refused(tied) = &ties
                    && found.len() > group.len()
                {
                    return Err(tied(&group, &found));
                }
                for (wanted, at) in group.into_iter().zip(found) {
                    matched[wanted] = Some(at);
                }
            }
        }
    }
    Ok(matched)
}

#[cfg(test)]
mod tests;
