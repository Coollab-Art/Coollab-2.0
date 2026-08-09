//! Ranking candidate names against a mistyped one, so an error can list what the
//! caller could have written instead, likeliest first. Used by the test runner's
//! `--file`/`--folder` filters and by every by-name lookup in the compiler
//! (pins, shader outputs, vertex attributes, bindings).

use rapidfuzz::fuzz::ratio;
use std::cmp::Ordering;

/// Unique `candidates` reordered best-first by similarity to `query` (a typo'd
/// name). A `*` in `query` means it's an intended wildcard, not a typo, so
/// similarity ranking is meaningless - fall back to alphabetical order.
pub fn sorted_by_similarity<'a>(
    query: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Vec<&'a str> {
    let mut unique: Vec<&str> = candidates.into_iter().collect();
    unique.sort_unstable();
    unique.dedup();
    if !query.contains('*') {
        // Stable sort keeps the alphabetical order among equally-similar names.
        unique.sort_by(|a, b| {
            similarity(query, b)
                .partial_cmp(&similarity(query, a))
                .unwrap_or(Ordering::Equal)
        });
    }
    unique
}

/// The candidates joined best-first, for an error listing what the caller could
/// have written instead. Small sets only - it lists them all.
pub fn list_by_similarity<'a>(
    query: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> String {
    sorted_by_similarity(query, candidates).join(", ")
}

/// How close `candidate` is to a typo'd `query`, as a 0..=1 score (higher is
/// better). This is fuzzywuzzy's "partial ratio": the query is scored (via
/// `rapidfuzz`'s edit-distance `ratio`) against the best-matching *window* of the
/// candidate rather than the whole thing. Scoring the region the query actually
/// resembles is what lets it catch fragments (`strobe` -> `xmas_strobe`), typos
/// (`blurr` -> `blur`), and both at once (`strbe` -> `xmas_strobe`).
/// Case-insensitive.
pub fn similarity(query: &str, candidate: &str) -> f64 {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let candidate: Vec<char> = candidate.to_lowercase().chars().collect();
    if query.is_empty() || candidate.is_empty() {
        return 0.0;
    }
    if query.len() >= candidate.len() {
        return ratio(query.iter().copied(), candidate.iter().copied());
    }
    candidate
        .windows(query.len())
        .map(|window| ratio(query.iter().copied(), window.iter().copied()))
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_ranks_close_typo_first() {
        let ranked = sorted_by_similarity("blurr", ["voronoi", "blur", "box_blur", "gradient"]);
        assert_eq!(ranked[0], "blur");
    }

    #[test]
    fn a_fragment_beats_a_shared_prefix() {
        // `strobe` is a fragment of `xmas_strobe`, which is what the user meant -
        // it must outrank `starnest` (a mere shared `st` prefix).
        let ranked = sorted_by_similarity("strobe", ["starnest", "xmas_strobe", "blur"]);
        assert_eq!(ranked[0], "xmas_strobe");
    }

    #[test]
    fn a_fragment_with_a_typo_still_matches() {
        // `strbe` is `strobe` with a dropped letter, inside `xmas_strobe` - a typo
        // and a fragment at once. Neither a plain substring test nor prefix-based
        // scoring would catch it, but window-based fuzzy matching does.
        let ranked = sorted_by_similarity("strbe", ["starnest", "xmas_strobe", "blur"]);
        assert_eq!(ranked[0], "xmas_strobe");
    }

    #[test]
    fn a_wildcard_query_falls_back_to_alphabetical() {
        let ranked = sorted_by_similarity("blur*", ["voronoi", "blur", "gradient"]);
        assert_eq!(ranked, vec!["blur", "gradient", "voronoi"]);
    }
}
