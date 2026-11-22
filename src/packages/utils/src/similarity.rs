//! Fuzzy ranking of names against a query: what a search box lists
//! ([`ranked_by_similarity`]), and the candidates for a mistyped name, so an
//! error can list what the caller could have written instead, likeliest
//! first - every by-name lookup in the compiler (pins, shader outputs, vertex
//! attributes, bindings), the test runner's `--test`/`--group` filters.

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

/// The `items` whose best weighted [`similarity`] to `query` over their
/// `keys` - each a text and its weight - reaches `threshold`, best first;
/// equally close ones keep their order.
pub fn ranked_by_similarity<T, K: AsRef<str>, Keys: IntoIterator<Item = (K, f64)>>(
    query: &str,
    items: impl IntoIterator<Item = T>,
    keys: impl Fn(&T) -> Keys,
    threshold: f64,
) -> Vec<T> {
    let mut scored: Vec<(f64, T)> = (items.into_iter())
        .map(|item| {
            let score = (keys(&item).into_iter())
                .map(|(key, weight)| similarity(query, key.as_ref()) * weight)
                .fold(0.0, f64::max);
            (score, item)
        })
        .filter(|(score, _)| *score >= threshold)
        .collect();
    scored.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    scored.into_iter().map(|(_, item)| item).collect()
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

    /// An exact name outranks a category weighed less that matches as well,
    /// and a match below the threshold is dropped.
    #[test]
    fn weights_order_the_keys_and_the_threshold_drops_weak_matches() {
        let items = [
            ("Blur", "Stylize"),
            ("Glow", "Blur"),
            ("Noise", "Generators"),
        ];
        let ranked = ranked_by_similarity(
            "blur",
            items,
            |(name, category)| [(*name, 1.0), (*category, 0.6)],
            0.5,
        );
        assert_eq!(ranked, [("Blur", "Stylize"), ("Glow", "Blur")]);
    }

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
