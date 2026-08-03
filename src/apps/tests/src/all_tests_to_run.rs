use crate::Result;
use crate::test_definition::TestDef;
use crate::test_kind::Kind;
use rapidfuzz::fuzz::ratio;
use std::cmp::Ordering;
use strum::IntoEnumIterator;
use utils::is_snake_case;

/// Above this `similarity` (a 0..=1 score), a candidate file name is close enough
/// to a typo'd `--file` filter to be worth suggesting instead of listing every
/// file.
const WORD_SIMILARITY_THRESHOLD: f64 = 0.7;

#[derive(Default)]
pub struct Filters {
    pub kinds: Vec<Kind>,
    pub folders: Vec<String>,
    pub files: Vec<String>,

    pub ignore_kinds: Vec<Kind>,
    pub ignore_folders: Vec<String>,
    pub ignore_files: Vec<String>,
}

impl Filters {
    /// True iff `test` passes every filter.
    fn keep(&self, test: &TestDef) -> bool {
        let relative_dir = test.folder.as_str();
        let file = test.file.as_str();

        if !self.folders.is_empty()
            && !self.folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, relative_dir)
            })
        {
            return false;
        }

        if !self.files.is_empty()
            && !self
                .files
                .iter()
                .any(|filter| matches_wildcard(filter, file))
        {
            return false;
        }

        if !self.kinds.is_empty() && !self.kinds.contains(&test.kind) {
            return false;
        }

        if self.ignore_kinds.contains(&test.kind) {
            return false;
        }

        if self.ignore_folders.iter().any(|folder| {
            let normalized = folder.replace('\\', "/");
            folder_matches(&normalized, relative_dir)
        }) {
            return false;
        }

        if self
            .ignore_files
            .iter()
            .any(|skip| matches_wildcard(skip, file))
        {
            return false;
        }

        // Skip the "failing" folder unless filters explicitly target something
        // inside it. `--folder` and `--file` unlock failing tests (the user
        // asked for a specific path or file); `--kind` does NOT unlock (you
        // can ask for "all irgraph tests" without that meaning "include the
        // broken ones").
        let has_failing_unlock = !self.folders.is_empty() || !self.files.is_empty();
        if test.is_in_failing_folder() && !has_failing_unlock {
            return false;
        }

        true
    }

    pub fn errors_for_filters_not_corresponding_to_an_actual_file_or_folder(
        &self,
        all_tests: &[TestDef],
    ) -> Vec<String> {
        let mut errors = Vec::new();
        let folder_does_not_match = |pattern: &str| {
            let normalized = pattern.replace('\\', "/");
            !all_tests
                .iter()
                .any(|test| folder_matches(&normalized, &test.folder))
        };
        let file_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, &test.file))
        };

        // Folders drop the empty top-level one; both sets are deduped when listed.
        let file_candidates = || all_tests.iter().map(|test| test.file.as_str());
        let folder_candidates = || {
            all_tests
                .iter()
                .map(|test| test.folder.as_str())
                .filter(|folder| !folder.is_empty())
        };

        for filter in &self.folders {
            if folder_does_not_match(filter) {
                errors.push(folder_no_match_error(
                    "--folder",
                    filter,
                    folder_candidates(),
                ));
            }
        }
        for filter in &self.ignore_folders {
            if folder_does_not_match(filter) {
                errors.push(folder_no_match_error(
                    "--ignore-folder",
                    filter,
                    folder_candidates(),
                ));
            }
        }
        for filter in &self.files {
            if file_does_not_match(filter) {
                errors.push(file_no_match_error("--file", filter, file_candidates()));
            }
        }
        for filter in &self.ignore_files {
            if file_does_not_match(filter) {
                errors.push(file_no_match_error(
                    "--ignore-file",
                    filter,
                    file_candidates(),
                ));
            }
        }
        errors
    }
}

/// Discover and filter every test kind's specs. The "failing" folder holds
/// tests that are known to fail (e.g. unsupported features, driver bugs) - they
/// are skipped unless `filters.folders` / `filters.files` explicitly target
/// them. `filters.ignore_folders` / `filters.ignore_files` let the caller drop
/// specific folders or tests by pattern, useful for skipping tests that are
/// known broken on the current machine.
pub fn all_tests_to_run(filters: &Filters) -> Result<Vec<TestDef>> {
    let mut all_tests = all_tests()?;

    let filter_errors =
        filters.errors_for_filters_not_corresponding_to_an_actual_file_or_folder(&all_tests);
    if !filter_errors.is_empty() {
        return Err(filter_errors.join("\n").into());
    }

    all_tests.retain(|test| filters.keep(test));
    all_tests.sort_by(|a, b| a.file.cmp(&b.file));

    // Run only on filtered tests: when adding several with non-snake_case files
    // at once but running just one for now, we don't want every other unformatted
    // file blocking the test run.
    verify_files_are_snake_case(&all_tests)?;

    Ok(all_tests)
}

/// Every kind's tests, converged to `TestDefinition`. Each kind owns a `tests()`
/// that builds (and self-validates) its own specs; the variant -> `tests()`
/// mapping lives on `Kind` itself, so adding a kind is a `Kind` variant (plus a
/// `mod` line in `main`). See `99-Self-Contained Test Kinds.md`.
fn all_tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    for kind in Kind::iter() {
        all.extend(kind.tests()?);
    }
    Ok(all)
}

fn verify_files_are_snake_case(tests: &[TestDef]) -> Result<()> {
    let bad: Vec<&TestDef> = tests
        .iter()
        .filter(|test| test.kind != Kind::Models && !is_snake_case(&test.file))
        .collect();
    if !bad.is_empty() {
        let bad_list = bad
            .iter()
            .map(|test| {
                format!(
                    "  {:?} test '{}' (folder '{}')",
                    test.kind, test.file, test.folder
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "Test files must be snake_case. Just for the sake of consistency, and also - is forbidden because it is used to delimitate `test name` from `test case name` and from `frame index`.\n{bad_list}"
        )
        .into());
    }
    Ok(())
}

/// Checks if a file's relative directory starts with the given folder filter.
/// Both the filter and dir should use `/` as separator.
/// The filter supports `*` wildcards on each path component.
/// E.g. filter `atom*` matches dir `atomic` and `atomic/sub`.
fn folder_matches(filter: &str, dir: &str) -> bool {
    let filter_parts: Vec<&str> = filter.split('/').collect();
    let dir_parts: Vec<&str> = dir.split('/').collect();
    if filter_parts.len() > dir_parts.len() {
        return false;
    }
    filter_parts
        .iter()
        .zip(dir_parts.iter())
        .all(|(pattern, actual)| matches_wildcard(pattern, actual))
}

/// Matches `text` against a `pattern` that may contain `*` wildcards.
/// Each `*` matches any sequence of characters (including empty).
fn matches_wildcard(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return text == pattern; // No wildcard, exact match
    }

    let mut remaining = text;

    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            // First segment must match at the start
            if !remaining.starts_with(part) {
                return false;
            }
            remaining = &remaining[part.len()..];
        } else if i == parts.len() - 1 {
            // Last segment must match at the end
            if !remaining.ends_with(part) {
                return false;
            }
            remaining = &remaining[..remaining.len() - part.len()];
        } else {
            // Middle segments must appear in order
            match remaining.find(part) {
                Some(pos) => remaining = &remaining[pos + part.len()..],
                None => return false,
            }
        }
    }

    true
}

/// Deduplicated, sorted, comma-joined - for listing the available folders/files
/// back to the user when a filter matches nothing.
fn sorted_unique<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let mut unique: Vec<&str> = values.collect();
    unique.sort_unstable();
    unique.dedup();
    unique.join(", ")
}

/// There are few folders, so list them all - just reordered by similarity to the
/// mistyped `filter` so the likely intended one comes first.
fn folder_no_match_error<'a>(
    arg: &str,
    filter: &str,
    candidates: impl Iterator<Item = &'a str>,
) -> String {
    let available = sorted_by_similarity(filter, candidates).join(", ");
    format!("{arg} '{filter}' does not match any test folder. Available folders: {available}")
}

/// There can be many files, so suggest only the ones close to the mistyped
/// `filter` ("did you mean?"), falling back to the full list when none is close.
fn file_no_match_error<'a>(
    arg: &str,
    filter: &str,
    candidates: impl Iterator<Item = &'a str>,
) -> String {
    let ranked = sorted_by_similarity(filter, candidates);
    let suggestions: Vec<&str> = ranked
        .iter()
        .copied()
        .filter(|candidate| similarity(filter, candidate) >= WORD_SIMILARITY_THRESHOLD)
        .collect();
    let body = if suggestions.is_empty() {
        format!("Available files: {}", sorted_unique(ranked.iter().copied()))
    } else {
        format!("Did you mean: {}?", suggestions.join(", "))
    };
    format!("{arg} '{filter}' does not match any test file. {body}")
}

/// Unique `candidates` reordered best-first by similarity to `filter` (a typo'd
/// name). A `*` in `filter` means it's an intended wildcard, not a typo, so
/// similarity ranking is meaningless - fall back to alphabetical order.
fn sorted_by_similarity<'a>(
    filter: &str,
    candidates: impl Iterator<Item = &'a str>,
) -> Vec<&'a str> {
    let mut unique: Vec<&str> = candidates.collect();
    unique.sort_unstable();
    unique.dedup();
    if !filter.contains('*') {
        // Stable sort keeps the alphabetical order among equally-similar names.
        unique.sort_by(|a, b| {
            similarity(filter, b)
                .partial_cmp(&similarity(filter, a))
                .unwrap_or(Ordering::Equal)
        });
    }
    unique
}

/// How close `candidate` is to a typo'd `filter`, as a 0..=1 score (higher is
/// better). This is fuzzywuzzy's "partial ratio": the filter is scored (via
/// `rapidfuzz`'s edit-distance `ratio`) against the best-matching *window* of the
/// candidate rather than the whole thing. Scoring the region the filter actually
/// resembles is what lets it catch fragments (`strobe` -> `xmas_strobe`), typos
/// (`blurr` -> `blur`), and both at once (`strbe` -> `xmas_strobe`).
/// Case-insensitive.
fn similarity(filter: &str, candidate: &str) -> f64 {
    let filter: Vec<char> = filter.to_lowercase().chars().collect();
    let candidate: Vec<char> = candidate.to_lowercase().chars().collect();
    if filter.is_empty() || candidate.is_empty() {
        return 0.0;
    }
    if filter.len() >= candidate.len() {
        return ratio(filter.iter().copied(), candidate.iter().copied());
    }
    candidate
        .windows(filter.len())
        .map(|window| ratio(filter.iter().copied(), window.iter().copied()))
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_ranks_close_typo_first() {
        let ranked = sorted_by_similarity(
            "blurr",
            ["voronoi", "blur", "box_blur", "gradient"].into_iter(),
        );
        assert_eq!(ranked[0], "blur");
    }

    #[test]
    fn a_fragment_beats_a_shared_prefix() {
        // `strobe` is a fragment of `xmas_strobe`, which is what the user meant -
        // it must outrank `starnest` (a mere shared `st` prefix).
        let ranked =
            sorted_by_similarity("strobe", ["starnest", "xmas_strobe", "blur"].into_iter());
        assert_eq!(ranked[0], "xmas_strobe");
    }

    #[test]
    fn a_fragment_with_a_typo_still_matches() {
        // `strbe` is `strobe` with a dropped letter, inside `xmas_strobe` - a typo
        // and a fragment at once. Neither a plain substring test nor prefix-based
        // scoring would catch it, but window-based fuzzy matching does.
        let ranked = sorted_by_similarity("strbe", ["starnest", "xmas_strobe", "blur"].into_iter());
        assert_eq!(ranked[0], "xmas_strobe");
        let error = file_no_match_error("--file", "strbe", ["starnest", "xmas_strobe"].into_iter());
        assert!(error.contains("xmas_strobe"));
    }

    #[test]
    fn file_error_suggests_close_name_and_omits_far_ones() {
        let error = file_no_match_error(
            "--file",
            "blurr",
            ["voronoi", "blur", "gradient"].into_iter(),
        );
        assert!(error.contains("Did you mean"));
        assert!(error.contains("blur"));
        assert!(!error.contains("voronoi"));
        assert!(!error.contains("gradient"));
    }

    #[test]
    fn file_error_lists_all_when_nothing_is_close() {
        let error = file_no_match_error(
            "--file",
            "zzzzzzzz",
            ["voronoi", "blur", "gradient"].into_iter(),
        );
        assert!(error.contains("Available files"));
        assert!(error.contains("voronoi"));
        assert!(error.contains("blur"));
        assert!(error.contains("gradient"));
    }

    #[test]
    fn wildcard_filter_falls_back_to_alphabetical_order() {
        let ranked = sorted_by_similarity("bl*", ["voronoi", "gradient", "blur"].into_iter());
        assert_eq!(ranked, vec!["blur", "gradient", "voronoi"]);
    }
}
