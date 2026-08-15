use crate::Result;
use crate::test_definition::TestDef;
use crate::test_kind::Kind;
use strum::IntoEnumIterator;
use utils::{is_snake_case, similarity, sorted_by_similarity};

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
        let group = test.folder.as_str();
        let file = test.file.as_str();

        if !self.folders.is_empty()
            && !self
                .folders
                .iter()
                .any(|filter| matches_wildcard(filter, group))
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

        if self
            .ignore_folders
            .iter()
            .any(|skip| matches_wildcard(skip, group))
        {
            return false;
        }

        if self
            .ignore_files
            .iter()
            .any(|skip| matches_wildcard(skip, file))
        {
            return false;
        }

        // Skip the "failing" group unless filters explicitly target something
        // inside it. `--folder` and `--file` unlock failing tests (the user
        // asked for a specific path or file); `--kind` does NOT unlock (you
        // can ask for "all graph tests" without that meaning "include the
        // broken ones").
        let has_failing_unlock = !self.folders.is_empty() || !self.files.is_empty();
        if test.is_in_failing_group() && !has_failing_unlock {
            return false;
        }

        true
    }

    /// Only the *inclusive* filters are validated. A `--folder`/`--file` that
    /// matches nothing means the run does nothing, so the user has to be told;
    /// an `--ignore-*` that matches nothing is a no-op, and the habitual
    /// exclusion `--ignore-folder "_extras*"` has to survive kinds that have no
    /// such group at all.
    /// See `151-Test Folder Layout.md`.
    pub fn errors_for_filters_not_corresponding_to_an_actual_file_or_folder(
        &self,
        all_tests: &[TestDef],
    ) -> Vec<String> {
        let mut errors = Vec::new();
        let folder_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, &test.folder))
        };
        let file_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, &test.file))
        };

        // Both sets are deduped when listed back to the user.
        let file_candidates = || all_tests.iter().map(|test| test.file.as_str());
        let folder_candidates = || all_tests.iter().map(|test| test.folder.as_str());

        for filter in &self.folders {
            if folder_does_not_match(filter) {
                errors.push(folder_no_match_error(
                    "--folder",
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
        errors
    }
}

/// Narrow every discovered test down to the ones this run should execute. The
/// "failing" folder holds tests that are known to fail (e.g. unsupported features,
/// driver bugs) - they are skipped unless `filters.folders` / `filters.files`
/// explicitly target them. `filters.ignore_folders` / `filters.ignore_files` let the
/// caller drop specific folders or tests by pattern, useful for skipping tests that
/// are known broken on the current machine.
///
/// Takes the whole set rather than discovering it, because `main` needs the
/// unfiltered list too - `verify_no_orphan_references` can only tell an orphaned
/// reference from one belonging to a test this run skipped if it sees every test.
pub fn tests_to_run(mut all_tests: Vec<TestDef>, filters: &Filters) -> Result<Vec<TestDef>> {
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
///   nothing deeper (see `test_discovery`), and `--folder` matching relies on it -
///   a group is compared as a single wildcard pattern, with no path handling. So
///   `/` is out (the only way to get one is `graph_tests` joining a nested
///   `module_path!()`; the file-based kinds take a single directory name and can't
///   express it) and so is `\`, legal in a Unix directory name.
/// - It is **embedded verbatim in every reference filename**
///   (`<test>-<kind>-<group>.png`), so it cannot contain `-`, which `is_ref_file`
///   splits those names on - the same reason test names are snake_case.
///
/// Checked over every kind at once, and before filtering, because the filtering is
/// one of the things relying on it.
fn verify_groups_are_snake_case(tests: &[TestDef]) -> Result<()> {
    let bad: Vec<String> = tests
        .iter()
        .filter(|test| !is_snake_case(&test.folder))
        .map(|test| {
            format!(
                "  {:?} test '{}' in group '{}'",
                test.kind, test.file, test.folder
            )
        })
        .collect();
    if !bad.is_empty() {
        return Err(format!(
            "A test's group must be a single snake_case folder: tests are exactly \
             <kind>_tests/<group>/<test> deep, and the group goes into every reference \
             filename. Fix these:\n{}",
            bad.join("\n")
        )
        .into());
    }
    Ok(())
}

fn verify_files_are_snake_case(tests: &[TestDef]) -> Result<()> {
    let bad: Vec<&TestDef> = tests
        .iter()
        .filter(|test| !is_snake_case(&test.file))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extras_idiom_covers_every_group_form_and_nothing_else() {
        // The everyday loop is `--ignore-folder "_extras*"`, so this single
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
}
