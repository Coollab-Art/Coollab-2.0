use crate::test_definition::{Kind, TestDefinition};
use crate::{irgraph_tests, isf_tests, shadertoy_tests};
use colored::Colorize;
use utils::is_snake_case;

#[derive(Default)]
pub struct Filters {
    /// Include only tests whose `folder` is
    /// matched by one of these (`*` wildcards allowed).
    pub folders: Vec<String>,
    /// `--file <PATTERN>`: include only tests whose file matches one of
    /// these (`*` wildcards allowed).
    pub files: Vec<String>,
    /// `--kind <the kind>`: include only tests of one of these kinds.
    /// Orthogonal to `folders` (folders are kind-agnostic).
    pub kinds: Vec<Kind>,
    /// `--ignore-folder <PATTERN>`: exclude tests whose `relative_dir`
    /// matches one of these (same matching rules as `folders`,
    /// `*` wildcards allowed).
    pub ignore_folders: Vec<String>,
    /// `--ignore-file <PATTERN>`: exclude tests whose file matches one of
    /// these (`*` wildcards allowed).
    pub ignore_files: Vec<String>,
}

impl Filters {
    /// True if `test` passes every filter.
    fn keep(&self, test: &TestDefinition) -> bool {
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

        if !self.ignore_folders.is_empty()
            && self.ignore_folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, relative_dir)
            })
        {
            return false;
        }

        if !self.ignore_files.is_empty()
            && self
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
        all_tests: &[TestDefinition],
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

        // Listed in the error messages so a typo'd filter shows what was actually
        // available. Folders drop the empty top-level one; both are deduped + sorted.
        let available_folders = sorted_unique(
            all_tests
                .iter()
                .map(|test| test.folder.as_str())
                .filter(|f| !f.is_empty()),
        );
        let available_files = sorted_unique(all_tests.iter().map(|test| test.file.as_str()));

        for folder in &self.folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--folder '{folder}' does not match any test folder. Available folders: {available_folders}"
                ));
            }
        }
        for folder in &self.ignore_folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--ignore-folder '{folder}' does not match any test folder. Available folders: {available_folders}"
                ));
            }
        }
        for filter in &self.files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--file '{filter}' does not match any test file. Available files: {available_files}"
                ));
            }
        }
        for filter in &self.ignore_files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--ignore-file '{filter}' does not match any test file. Available files: {available_files}"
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
pub fn all_tests_to_run(filters: &Filters) -> Vec<TestDefinition> {
    let mut all_tests = all_tests();

    let filter_errors =
        filters.errors_for_filters_not_corresponding_to_an_actual_file_or_folder(&all_tests);
    if !filter_errors.is_empty() {
        for error in &filter_errors {
            eprintln!("ERROR: {error}");
        }
        std::process::exit(1);
    }

    // Uniqueness must be checked on the pre-filter set: a duplicate file in
    // `failing/` or one excluded by `--ignore-file` is still a real conflict.
    // It would otherwise only surface the next time someone runs with
    // different filters, by which point two tests are silently overwriting
    // each other's reference image.
    enforce_unique_files_or_exit(&all_tests);

    all_tests.retain(|test| filters.keep(test));
    all_tests.sort_by(|a, b| a.file.cmp(&b.file));

    // Run only on filtered tests: when adding several with non-snake_case files
    // at once but running just one for now, we don't want every other unformatted
    // file blocking the test run.
    enforce_snake_case_files_or_exit(&all_tests);

    all_tests
}

/// Every kind's tests, converged to `TestDefinition`. Each kind owns a `tests()` that
/// builds (and self-validates) its own specs; adding a kind is one entry here
/// (plus a `Kind` variant and a `mod` line in `main`). `Vec` of fn pointers so
/// the list takes no manual length. See `99-Self-Contained Test Kinds.md`.
fn all_tests() -> Vec<TestDefinition> {
    let kinds: Vec<fn() -> Vec<TestDefinition>> = vec![
        isf_tests::tests,
        irgraph_tests::tests,
        shadertoy_tests::tests,
    ];
    kinds
        .into_iter()
        .flat_map(|kind_tests| kind_tests())
        .collect()
}

fn enforce_unique_files_or_exit(tests: &[TestDefinition]) {
    let mut by_file = std::collections::HashMap::<&str, Vec<&TestDefinition>>::new();
    for test in tests {
        by_file.entry(&test.file).or_default().push(test);
    }
    let mut has_errors = false;
    for (file, dupes) in &by_file {
        if dupes.len() > 1 {
            eprintln!("ERROR: Multiple tests with file name '{file}', please rename:");
            for test in dupes {
                eprintln!("  {:?} test (folder '{}')", test.kind, test.folder);
            }
            has_errors = true;
        }
    }
    if has_errors {
        std::process::exit(1);
    }
}

fn enforce_snake_case_files_or_exit(tests: &[TestDefinition]) {
    let bad: Vec<&TestDefinition> = tests
        .iter()
        .filter(|test| !is_snake_case(&test.file))
        .collect();
    if !bad.is_empty() {
        eprintln!(
            "{}: Test files must be snake_case. Just for the sake of consistency, and also - is forbidden because it is used to delimitate `test name` from `test case name` and from `frame index`.",
            "ERROR".red()
        );
        for test in &bad {
            eprintln!(
                "  {:?} test '{}' (folder '{}')",
                test.kind, test.file, test.folder
            );
        }
        std::process::exit(1);
    }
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
