use super::{Kind, Test};
use crate::rtgraph_tests::{all_rtgraph_source_file_stems, all_runtime_graph_tests};
use crate::test_isf::{collect_isf_files, load_isf_test_cases};
use colored::Colorize;
use utils::is_snake_case;

#[derive(Default)]
pub struct Filters {
    /// `--folder <PATTERN>`: include only tests whose `relative_dir` is
    /// matched by one of these (`*` wildcards allowed).
    pub folders: Vec<String>,
    /// `--file <PATTERN>`: include only tests whose file matches one of
    /// these (`*` wildcards allowed).
    pub files: Vec<String>,
    /// `--kind <isf|rtgraph>`: include only tests of one of these kinds.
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
    pub fn keep(&self, test: &Test) -> bool {
        let relative_dir = test.relative_dir();
        let file = test.file();

        if !self.folders.is_empty()
            && !self.folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, &relative_dir)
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

        if !self.kinds.is_empty() && !self.kinds.contains(&test.kind()) {
            return false;
        }

        if !self.ignore_folders.is_empty()
            && self.ignore_folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, &relative_dir)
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
        // can ask for "all rtgraph tests" without that meaning "include the
        // broken ones").
        let has_failing_unlock = !self.folders.is_empty() || !self.files.is_empty();
        if test.is_in_failing_folder() && !has_failing_unlock {
            return false;
        }

        true
    }

    pub fn errors_for_filters_not_corresponding_to_an_actual_file_or_folder(
        &self,
        all_tests: &[Test],
    ) -> Vec<String> {
        let all_dirs: Vec<String> = all_tests.iter().map(|test| test.relative_dir()).collect();
        let mut errors = Vec::new();
        let folder_does_not_match = |pattern: &str| {
            let normalized = pattern.replace('\\', "/");
            !all_dirs.iter().any(|dir| folder_matches(&normalized, dir))
        };
        let file_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, test.file()))
        };
        for folder in &self.folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--folder '{folder}' does not match any ISF folder under isf-tests/ or any runtime graph folder in src/rtgraph_tests"
                ));
            }
        }
        for folder in &self.ignore_folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--ignore-folder '{folder}' does not match any ISF folder under isf-tests/ or any runtime graph folder in src/rtgraph_tests"
                ));
            }
        }
        for filter in &self.files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--file '{filter}' does not match any file (.fs under isf-tests/ or .rs in src/rtgraph_tests)"
                ));
            }
        }
        for filter in &self.ignore_files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--ignore-file '{filter}' does not match any file (.fs under isf-tests/ or .rs in src/rtgraph_tests)"
                ));
            }
        }
        errors
    }
}

/// Discover and filter all tests: ISF `.fs` files under the ISF root plus
/// the registered runtime graph specs in rtgraph_tests. The "failing" folder holds tests that
/// are known to fail (e.g. unsupported features, driver bugs) - they are
/// skipped unless `filters.folders` / `filters.files` explicitly target them.
/// `filters.ignore_folders` / `filters.ignore_files` let the caller drop
/// specific folders or tests by pattern, useful for skipping tests that are
/// known broken on the current machine.
pub fn discover_tests(filters: &Filters) -> Vec<Test> {
    let mut all_tests: Vec<Test> = collect_isf_files()
        .into_iter()
        .map(|path| {
            // Load ISF test cases at discovery so a malformed sidecar surfaces
            // before any test runs, matching RuntimeGraphTestSpec's behaviour.
            let test_cases = load_isf_test_cases(&path).unwrap_or_else(|e| {
                panic!(
                    "Failed to load ISF test config for '{}': {e}",
                    path.display()
                )
            });
            Test::Isf { path, test_cases }
        })
        .chain(
            all_runtime_graph_tests()
                .into_iter()
                .map(Test::RuntimeGraph),
        )
        .collect();

    // Catch a graph test file that was never added to a `runtime_graph_tests!`
    // list - it isn't `mod`-declared, so it silently never runs. Checked before
    // the filter-match errors below so a dev running `--file my_test` gets "you
    // forgot to register it" instead of the misleading "no such file".
    enforce_all_rtgraph_files_registered_or_exit(&all_tests);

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
    all_tests.sort_by(|a, b| a.file().cmp(b.file()));

    // Run only on filtered tests: when adding several with non-snake_case files
    // at once but running just one for now, we don't want every other unformatted
    // file blocking the test run.
    enforce_snake_case_files_or_exit(&all_tests);

    all_tests
}

/// Exits if a `.rs` file under `rtgraph_tests/` isn't registered as a test -
/// the convention is that every non-`mod.rs` file there is a graph test, and an
/// unregistered one (missing from its `runtime_graph_tests!` list) never runs.
fn enforce_all_rtgraph_files_registered_or_exit(tests: &[Test]) {
    let registered: std::collections::HashSet<&str> = tests
        .iter()
        .filter_map(|test| match test {
            Test::RuntimeGraph(spec) => Some(spec.file),
            Test::Isf { .. } => None,
        })
        .collect();
    let unregistered: Vec<String> = all_rtgraph_source_file_stems()
        .into_iter()
        .filter(|stem| !registered.contains(stem.as_str()))
        .collect();
    if !unregistered.is_empty() {
        eprintln!(
            "{}: rtgraph test file(s) on disk are not registered and will never run: {}.\n  Add each to the `runtime_graph_tests!(...)` list in its folder's mod.rs.",
            "ERROR".red(),
            unregistered.join(", ")
        );
        std::process::exit(1);
    }
}

fn enforce_unique_files_or_exit(tests: &[Test]) {
    let mut by_file: std::collections::HashMap<&str, Vec<&Test>> = std::collections::HashMap::new();
    for test in tests {
        by_file.entry(test.file()).or_default().push(test);
    }
    let mut has_errors = false;
    for (file, dupes) in &by_file {
        if dupes.len() > 1 {
            eprintln!("ERROR: Multiple tests with file name '{file}', please rename:");
            for test in dupes {
                match test {
                    Test::Isf { path, .. } => eprintln!("  ISF file: {}", path.display()),
                    Test::RuntimeGraph(spec) => {
                        eprintln!("  graph test (folder '{}')", spec.folder)
                    }
                }
            }
            has_errors = true;
        }
    }
    if has_errors {
        std::process::exit(1);
    }
}

fn enforce_snake_case_files_or_exit(tests: &[Test]) {
    let bad: Vec<&Test> = tests
        .iter()
        .filter(|test| !is_snake_case(test.file()))
        .collect();
    if !bad.is_empty() {
        eprintln!(
            "{}: Test files must be snake_case. Just for the sake of consistency, and also - is forbidden because it is used to delimitate `test name` from `test case name` and from `frame index`.",
            "ERROR".red()
        );
        for test in &bad {
            match test {
                Test::Isf { path, .. } => eprintln!("  ISF file: {}", path.display()),
                Test::RuntimeGraph(spec) => {
                    eprintln!("  graph test '{}' (folder '{}')", spec.file, spec.folder)
                }
            }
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
