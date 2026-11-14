use crate::Result;
use crate::test_definition::TestDef;
use crate::test_kind::Kind;
use strum::IntoEnumIterator;
use utils::{is_snake_case, similarity, sorted_by_similarity, user_error};

/// Above this `similarity` (a 0..=1 score), a candidate test name is close enough
/// to a typo'd `--test` filter to be worth suggesting instead of listing every
/// test.
const WORD_SIMILARITY_THRESHOLD: f64 = 0.7;

/// Which tests to run, shared by the snapshot suite and the benchmark.
#[derive(Default, clap::Args)]
pub struct Filters {
    /// Run only tests of a given kind: 'isf', 'graph', etc. (repeatable)
    #[arg(long = "kind", value_name = "KIND", value_parser = parse_kind)]
    pub kinds: Vec<Kind>,

    /// Run tests in a specific group (repeatable, supports * wildcards)
    #[arg(long = "group", value_name = "PATTERN")]
    pub groups: Vec<String>,

    /// Run a specific test by name (repeatable, supports * wildcards)
    #[arg(long = "test", value_name = "PATTERN")]
    pub tests: Vec<String>,

    /// Exclude a kind from the run (repeatable)
    #[arg(long = "ignore-kind", value_name = "KIND", value_parser = parse_kind)]
    pub ignore_kinds: Vec<Kind>,

    /// Exclude a group from the run (repeatable, supports * wildcards)
    #[arg(long = "ignore-group", value_name = "PATTERN")]
    pub ignore_groups: Vec<String>,

    /// Exclude a test by name (repeatable, supports * wildcards)
    #[arg(long = "ignore-test", value_name = "PATTERN")]
    pub ignore_tests: Vec<String>,
}

fn parse_kind(value: &str) -> std::result::Result<Kind, String> {
    Kind::from_arg(value).map_err(|error| error.to_string())
}

impl Filters {
    /// True iff `test` passes every filter.
    fn keep(&self, test: &TestDef) -> bool {
        if !self.groups.is_empty()
            && !self
                .groups
                .iter()
                .any(|filter| matches_wildcard(filter, &test.group))
        {
            return false;
        }

        if !self.tests.is_empty()
            && !self
                .tests
                .iter()
                .any(|filter| matches_wildcard(filter, &test.name))
        {
            return false;
        }

        if !self.kinds.is_empty() && !self.kinds.contains(&test.kind) {
            return false;
        }

        if self.ignore_kinds.contains(&test.kind) {
            return false;
        }

        if self
            .ignore_groups
            .iter()
            .any(|skip| matches_wildcard(skip, &test.group))
        {
            return false;
        }

        if self
            .ignore_tests
            .iter()
            .any(|skip| matches_wildcard(skip, &test.name))
        {
            return false;
        }

        // Skip the "failing" group unless filters explicitly target something
        // inside it. `--group` and `--test` unlock failing tests (the user
        // asked for a specific group or test); `--kind` does NOT unlock (you
        // can ask for "all graph tests" without that meaning "include the
        // broken ones").
        let has_failing_unlock = !self.groups.is_empty() || !self.tests.is_empty();
        if test.is_in_failing_group() && !has_failing_unlock {
            return false;
        }

        true
    }

    /// Only the *inclusive* filters are validated. A `--group`/`--test` that
    /// matches nothing means the run does nothing, so the user has to be told;
    /// an `--ignore-*` that matches nothing is a no-op, and the habitual
    /// exclusion `--ignore-group "_extras*"` has to survive kinds that have no
    /// such group at all.
    /// See `151-Test Folder Layout.md`.
    pub fn errors_for_filters_matching_nothing(&self, all_tests: &[TestDef]) -> Vec<String> {
        let mut errors = Vec::new();
        let group_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, &test.group))
        };
        let test_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, &test.name))
        };

        // Both sets are deduped when listed back to the user.
        let test_candidates = || all_tests.iter().map(|test| test.name.as_str());
        let group_candidates = || all_tests.iter().map(|test| test.group.as_str());

        for filter in &self.groups {
            if group_does_not_match(filter) {
                errors.push(group_no_match_error(filter, group_candidates()));
            }
        }
        for filter in &self.tests {
            if test_does_not_match(filter) {
                errors.push(test_no_match_error(filter, test_candidates()));
            }
        }
        errors
    }
}

/// Narrow every discovered test down to the ones this run should execute. The
/// "failing" group holds tests that are known to fail (e.g. unsupported features,
/// driver bugs) - they are skipped unless `filters.groups` / `filters.tests`
/// explicitly target them. `filters.ignore_groups` / `filters.ignore_tests` let the
/// caller drop specific groups or tests by pattern, useful for skipping tests that
/// are known broken on the current machine.
///
/// Takes the whole set rather than discovering it, because `main` needs the
/// unfiltered list too - `verify_no_orphan_references` can only tell an orphaned
/// reference from one belonging to a test this run skipped if it sees every test.
pub fn tests_to_run(mut all_tests: Vec<TestDef>, filters: &Filters) -> Result<Vec<TestDef>> {
    let filter_errors = filters.errors_for_filters_matching_nothing(&all_tests);
    if !filter_errors.is_empty() {
        return Err(user_error!("{}", filter_errors.join("\n")));
    }

    all_tests.retain(|test| filters.keep(test));
    // Same order as the `refs/` tree: kind, then group, then test.
    all_tests.sort_by_key(|test| (test.kind.to_string(), test.group.clone(), test.name.clone()));

    // Run only on filtered tests: when adding several with non-snake_case names
    // at once but running just one for now, we don't want every other unformatted
    // name blocking the test run.
    verify_test_names_are_snake_case(&all_tests)?;

    Ok(all_tests)
}

/// Every kind's tests, converged to `TestDef`. Each kind owns a `tests()`
/// that builds (and self-validates) its own specs; the variant -> `tests()`
/// mapping lives on `Kind` itself, so adding a kind is a `Kind` variant (plus a
/// `mod` line in `main`). See `99-Self-Contained Test Kinds.md`.
pub fn all_tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    for kind in Kind::iter() {
        all.extend(kind.tests()?);
    }
    verify_groups_are_snake_case(&all)?;
    Ok(all)
}

/// A group name has to survive two things at once, and snake_case is what covers
/// both:
///
/// - It is **one path component**. The layout is `<kind>_tests/<group>/<test>` and
///   nothing deeper (see `test_discovery`), and `--group` matching relies on it -
///   a group is compared as a single wildcard pattern, with no path handling. So
///   `/` is out (the only way to get one is `graph_tests` joining a nested
///   `module_path!()`; the file-based kinds take a single directory name and can't
///   express it) and so is `\`, legal in a Unix directory name.
/// - It is **a directory level of `refs/`** (`refs/<kind>/<group>/<test>.png`) and
///   is **embedded verbatim in every `tmp/` filename** (`<kind>-<group>-<test>.png`,
///   since tmp is flat), so it should not contain `-`, the separator those flat
///   names use - the same reason test names are snake_case.
///
/// Checked over every kind at once, and before filtering, because the filtering is
/// one of the things relying on it.
fn verify_groups_are_snake_case(tests: &[TestDef]) -> Result<()> {
    let bad: Vec<String> = tests
        .iter()
        .filter(|test| !is_snake_case(&test.group))
        .map(|test| {
            format!(
                "  {:?} test '{}' in group '{}'",
                test.kind, test.name, test.group
            )
        })
        .collect();
    if !bad.is_empty() {
        return Err(user_error!(
            "A test's group must be a single snake_case folder: tests are exactly \
         <kind>_tests/<group>/<test> deep, and the group is a folder level of refs/ \
         and part of every tmp/ filename. Fix these:\n{}",
            bad.join("\n")
        ));
    }
    Ok(())
}

fn verify_test_names_are_snake_case(tests: &[TestDef]) -> Result<()> {
    let bad: Vec<&TestDef> = tests
        .iter()
        .filter(|test| !is_snake_case(&test.name))
        .collect();
    if !bad.is_empty() {
        let bad_list = bad
            .iter()
            .map(|test| {
                format!(
                    "  {:?} test '{}' (group '{}')",
                    test.kind, test.name, test.group
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Err(user_error!(
            "Test names must be snake_case. Just for the sake of consistency, and also - is forbidden because it is used to delimitate `test name` from `variant name` and from `frame index`.\n{bad_list}"
        ));
    }
    Ok(())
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

/// Deduplicated, sorted, comma-joined - for listing the available groups/tests
/// back to the user when a filter matches nothing.
fn sorted_unique<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let mut unique: Vec<&str> = values.collect();
    unique.sort_unstable();
    unique.dedup();
    unique.join(", ")
}

/// There are few groups, so list them all - just reordered by similarity to the
/// mistyped `filter` so the likely intended one comes first.
fn group_no_match_error<'a>(filter: &str, candidates: impl Iterator<Item = &'a str>) -> String {
    let available = sorted_by_similarity(filter, candidates).join(", ");
    format!("--group '{filter}' does not match any test group. Available groups: {available}")
}

/// There can be many tests, so suggest only the ones close to the mistyped
/// `filter` ("did you mean?"), falling back to the full list when none is close.
fn test_no_match_error<'a>(filter: &str, candidates: impl Iterator<Item = &'a str>) -> String {
    let ranked = sorted_by_similarity(filter, candidates);
    let suggestions: Vec<&str> = ranked
        .iter()
        .copied()
        .filter(|candidate| similarity(filter, candidate) >= WORD_SIMILARITY_THRESHOLD)
        .collect();
    let body = if suggestions.is_empty() {
        format!("Available tests: {}", sorted_unique(ranked.iter().copied()))
    } else {
        format!("Did you mean: {}?", suggestions.join(", "))
    };
    format!("--test '{filter}' does not match any test. {body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extras_idiom_covers_every_group_form_and_nothing_else() {
        // The everyday loop is `--ignore-group "_extras*"`, so this single
        // pattern is what keeps the slow groups out of it.
        let ignored = |group: &str| matches_wildcard("_extras*", group);

        assert!(ignored("_extras")); // bare - the common case for most kinds
        assert!(ignored("_extras_with_refs")); // subdivided
        assert!(ignored("_extras_with_no_refs"));
        assert!(!ignored("core"));
        assert!(!ignored("atomic"));
        // Not a loose match on the word: a group has to opt in with the `_`.
        assert!(!ignored("extras"));
        assert!(!ignored("extraspecial"));
    }

    #[test]
    fn a_wildcard_is_allowed_to_match_nothing() {
        // `*` matches the empty sequence - it is not "one or more characters" -
        // so `audio*` covers a bare `audio` group as well as its subdivisions.
        // This is what makes the single `_extras*` pattern above cover `_extras`.
        assert!(matches_wildcard("audio*", "audio"));
        assert!(matches_wildcard("audio*", "audio_playback"));
        assert!(matches_wildcard("*", ""));
        assert!(matches_wildcard("a*b", "ab"));
    }

    #[test]
    fn a_fragment_with_a_typo_still_matches() {
        // `strbe` is `strobe` with a dropped letter, inside `xmas_strobe` - a typo
        // and a fragment at once. `utils`'s window-based fuzzy matching catches it;
        // here we only check the error message carries the suggestion through.
        let error = test_no_match_error("strbe", ["starnest", "xmas_strobe"].into_iter());
        assert!(error.contains("xmas_strobe"));
    }

    #[test]
    fn test_error_suggests_close_name_and_omits_far_ones() {
        let error = test_no_match_error("blurr", ["voronoi", "blur", "gradient"].into_iter());
        assert!(error.contains("Did you mean"));
        assert!(error.contains("blur"));
        assert!(!error.contains("voronoi"));
        assert!(!error.contains("gradient"));
    }

    #[test]
    fn test_error_lists_all_when_nothing_is_close() {
        let error = test_no_match_error("zzzzzzzz", ["voronoi", "blur", "gradient"].into_iter());
        assert!(error.contains("Available tests"));
        assert!(error.contains("voronoi"));
        assert!(error.contains("blur"));
        assert!(error.contains("gradient"));
    }
}
