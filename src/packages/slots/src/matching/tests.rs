use super::*;
use crate::ElementRole;

const OPACITY: Role = Role::Element(ElementRole::Opacity);
const SIZE: Role = Role::Element(ElementRole::Size);

/// A candidate's role, and the rank it takes every wanted item at.
type Candidate = (Option<Role>, Option<TypeRank>);

#[derive(Debug, PartialEq)]
enum Refused {
    Mistyped {
        wanted: usize,
        candidate: usize,
    },
    Tied {
        wanted: Vec<usize>,
        candidates: Vec<usize>,
    },
}

/// Matches `wanted` with `candidates`, each a role and, for a candidate, the rank it takes every
/// wanted item at.
fn matched(
    wanted: &[Option<Role>],
    candidates: &[Candidate],
    ranks: &[TypeRank],
    refusing_ties: bool,
) -> Result<Vec<Option<usize>>, Refused> {
    let tied = |wanted: &[usize], candidates: &[usize]| Refused::Tied {
        wanted: wanted.to_vec(),
        candidates: candidates.to_vec(),
    };
    let ties = match refusing_ties {
        true => Ties::Refused(&tied),
        false => Ties::InOrder,
    };
    match_by_role_then_rank(
        &(wanted.iter().map(Option::as_ref)).collect::<Vec<_>>(),
        &(candidates.iter().map(|(role, _)| role.as_ref())).collect::<Vec<_>>(),
        |_, candidate| candidates[candidate].1,
        ranks,
        ties,
        |wanted, candidate| Refused::Mistyped { wanted, candidate },
    )
}

/// A candidate playing the wanted item's role takes it over one of a better rank.
#[test]
fn a_role_wins_over_any_rank() {
    let candidates = [
        (None, Some(TypeRank::Same)),
        (Some(OPACITY), Some(TypeRank::MeaningChanged)),
    ];
    for refusing_ties in [false, true] {
        let matched = matched(
            &[Some(OPACITY)],
            &candidates,
            &TypeRank::BEST_FIRST,
            refusing_ties,
        );
        assert_eq!(matched, Ok(vec![Some(1)]));
    }
}

/// The candidate playing the role but taking the type at none of the ranks allowed refuses the
/// match, rather than leaving the role to another candidate.
#[test]
fn a_role_played_by_a_candidate_of_another_type_is_refused() {
    let candidates = [
        (None, Some(TypeRank::Same)),
        (Some(OPACITY), Some(TypeRank::Subtype)),
    ];
    let matched = matched(&[Some(OPACITY)], &candidates, &[TypeRank::Same], true);
    assert_eq!(
        matched,
        Err(Refused::Mistyped {
            wanted: 0,
            candidate: 1
        })
    );
}

/// A wanted item whose role no candidate plays is matched by type.
#[test]
fn a_role_no_candidate_plays_is_matched_by_type() {
    let candidates = [(None, Some(TypeRank::Same))];
    let matched = matched(&[Some(SIZE)], &candidates, &TypeRank::BEST_FIRST, true);
    assert_eq!(matched, Ok(vec![Some(0)]));
}

/// The best rank first, and a rank not allowed never.
#[test]
fn the_best_rank_allowed_is_taken() {
    let candidates = [
        (None, Some(TypeRank::MeaningChanged)),
        (None, Some(TypeRank::Subtype)),
    ];
    let best = matched(&[None], &candidates, &TypeRank::BEST_FIRST, false);
    assert_eq!(best, Ok(vec![Some(1)]));
    let only_same = matched(&[None], &candidates, &[TypeRank::Same], false);
    assert_eq!(only_same, Ok(vec![None]));
}

/// Wanted items taking the same candidates are paired with them in order; in order, the extra
/// candidates are left, refusing ties, they are refused.
#[test]
fn wanted_items_of_the_same_candidates_are_paired_in_order() {
    const SAME: Candidate = (None, Some(TypeRank::Same));
    let paired = matched(&[None, None], &[SAME, SAME], &[TypeRank::Same], true);
    assert_eq!(paired, Ok(vec![Some(0), Some(1)]));
    let in_order = matched(&[None], &[SAME, SAME], &[TypeRank::Same], false);
    assert_eq!(in_order, Ok(vec![Some(0)]));
    let tied = matched(&[None], &[SAME, SAME], &[TypeRank::Same], true);
    assert_eq!(
        tied,
        Err(Refused::Tied {
            wanted: vec![0],
            candidates: vec![0, 1]
        })
    );
}

/// Refusing ties, a candidate playing a role no wanted item claimed is taken after those playing
/// none, and so ties with none of them: giving a candidate a role is how the user sets it apart.
/// In order, it is taken where it stands.
#[test]
fn refusing_ties_a_candidate_playing_an_unclaimed_role_comes_last() {
    const UNROLED: Candidate = (None, Some(TypeRank::Same));
    const ROLED: Candidate = (Some(OPACITY), Some(TypeRank::Same));
    let fallback = matched(&[None], &[ROLED], &[TypeRank::Same], true);
    assert_eq!(fallback, Ok(vec![Some(0)]));
    let after_unroled = matched(&[None, None], &[ROLED, UNROLED], &[TypeRank::Same], true);
    assert_eq!(after_unroled, Ok(vec![Some(1), Some(0)]));
    let set_apart = matched(&[None], &[ROLED, UNROLED], &[TypeRank::Same], true);
    assert_eq!(set_apart, Ok(vec![Some(1)]));
    let in_order = matched(&[None], &[ROLED, UNROLED], &[TypeRank::Same], false);
    assert_eq!(in_order, Ok(vec![Some(0)]));
}
