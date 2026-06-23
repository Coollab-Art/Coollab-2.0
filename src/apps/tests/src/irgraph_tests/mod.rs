//! Each test is a Rust function that builds an `IrGraph` directly
//! via the `compiler_backend::ir` builder API. Design rationale and rejected
//! alternatives in `80-Runtime Graph Snapshot Tests.md`.

mod atomic;
mod complex;
mod failing;

use crate::Result;
use crate::load_test_cases::load_test_cases;
use crate::test_definition::{Kind, TestDefinition};
use colored::Colorize;
use compiler_backend::ir::IrGraph;
use compiler_backend::system_variables::add_system_variables;
use std::path::{Path, PathBuf};

/// The IrGraph kind's whole public surface: concatenates each submodule's
/// hand-registered `tests()` aggregator (no auto-discovery like ISF), then
/// verifies every `.rs` file on disk is actually registered.
pub fn tests() -> Vec<TestDefinition> {
    let mut all = Vec::new();
    all.extend(atomic::tests());
    all.extend(complex::tests());
    all.extend(failing::tests());
    enforce_all_files_registered_or_exit(&all);
    all
}

/// Exits if a `.rs` file under `irgraph_tests/` isn't registered as a test -
/// the convention is that every non-`mod.rs` file there is a graph test, and an
/// unregistered one (missing from its `irgraph_tests!` list) never runs.
fn enforce_all_files_registered_or_exit(tests: &[TestDefinition]) {
    let registered: std::collections::HashSet<&str> =
        tests.iter().map(|test| test.file.as_str()).collect();
    let unregistered: Vec<String> = all_source_file_stems()
        .into_iter()
        .filter(|stem| !registered.contains(stem.as_str()))
        .collect();
    if !unregistered.is_empty() {
        eprintln!(
            "{}: irgraph test file(s) on disk are not registered and will never run: {}.\n  Add each to the `irgraph_tests!(...)` list in its folder's mod.rs.",
            "ERROR".red(),
            unregistered.join(", ")
        );
        std::process::exit(1);
    }
}

/// Declare every IrGraph test under a folder in one go. Each listed
/// `$module` is a `.rs` file beside the invoking `mod.rs`, expected to expose a
/// builder with the fixed signature
/// `pub fn test() -> Result<IrGraph>`. Each spec's `file`/`folder` is
/// derived from the file's compile-time module path. If a `<test_name>.json5`
/// sits next to the source file, it's loaded as the test cases (same convention
/// as ISF); cases vary purely by the variable overrides they apply, so the
/// graph is built once and reused for all of them.
///
/// ```ignore
/// // atomic/mod.rs
/// irgraph_tests!(load_image, resize_image);
///
/// // atomic/load_image.rs
/// pub fn test() -> Result<IrGraph> {
///     // build the graph
/// }
/// ```
#[macro_export]
macro_rules! irgraph_tests {
    ($($module:ident),* $(,)?) => {
        $(
            mod $module;
        )*
        pub fn tests() -> Vec<$crate::test_definition::TestDefinition> {
            vec![
                $(
                    $crate::irgraph_tests::irgraph_test_spec(
                        concat!(module_path!(), "::", stringify!($module)),
                        $module::test,
                    ),
                )*
            ]
        }
    };
}

/// Build the converged `Test` for one IrGraph test, deriving `file` and
/// `folder` from `module_path!()` at the call site. For a test in
/// `irgraph_tests::atomic::load_image`, this gives `file = "load_image"` and
/// `folder = "atomic"` - the source layout is the single source of truth for
/// test identity, no per-test duplication. The crate name and the kind module
/// (`irgraph_tests`) are dropped, leaving an in-kind folder symmetric with
/// ISF's so `--folder failing` matches both kinds uniformly.
pub fn irgraph_test_spec(module_path: &'static str, build: fn() -> Result<IrGraph>) -> TestDefinition {
    let mut segments: Vec<&str> = module_path.split("::").collect();
    let file = segments.pop().unwrap_or(module_path).to_owned();
    if !segments.is_empty() {
        segments.remove(0); // drop the crate name (e.g. "tests")
    }
    if !segments.is_empty() {
        segments.remove(0); // drop the kind module (e.g. "irgraph_tests")
    }
    let folder = segments.join("/");

    // Optional sidecar config next to the source file, e.g.
    //   src/irgraph_tests/atomic/load_image.json5
    // mirrors the ISF convention of `foo.fs` + `foo.json5`.
    // `load_test_cases` returns the default single case if the file is
    // absent; only a malformed file panics.
    let json5_path = sidecar_json5_path(module_path);
    let test_cases = load_test_cases(&json5_path).unwrap_or_else(|e| {
        panic!(
            "Failed to load sidecar config '{}': {e}",
            json5_path.display()
        )
    });

    TestDefinition {
        file,
        folder,
        kind: Kind::IrGraph,
        test_cases,
        build_irgraph: Box::new(build),
    }
}

/// Path to the sidecar JSON5 config for a test, derived from its
/// `module_path!()`. Convention: file modules under `src/` map 1:1 to the
/// module path, so `tests::irgraph_tests::atomic::load_image` lives at
/// `<crate-root>/src/irgraph_tests/atomic/load_image.rs` and its
/// sidecar is `load_image.json5` in the same folder.
fn sidecar_json5_path(module_path: &str) -> PathBuf {
    let mut segments: Vec<&str> = module_path.split("::").collect();
    if !segments.is_empty() {
        segments.remove(0); // drop crate name
    }
    let mut path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for segment in &segments {
        path.push(segment);
    }
    path.set_extension("json5");
    path
}

/// Start a graph that's already runnable by the runtime: empty topology plus
/// the global system variables (`Date`, `global_time_speed`) the runtime
/// requires on every blackboard. Use this instead of `IrGraph::default()`
/// in graph builders - missing the system variables surfaces as a runtime
/// panic, not a test failure.
///
/// HACK(Variables) We know it's clunky: `add_system_variables` is a workaround until the
/// Variables / Blackboard design is settled. The runtime panicking on a
/// missing built-in variable means "produce an IrGraph" is a two-step
/// dance (allocate the struct + register the well-known vars) instead of
/// one. See `Variable.md` / `Blackboard.md` in the vault for the ongoing
/// design and why we haven't converged on a cleaner constructor yet.
pub fn new_graph() -> IrGraph {
    let mut graph = IrGraph::default();
    add_system_variables(&mut graph);
    graph
}

/// Path to the 16:9 procedurally-generated test pattern. Regenerate
/// via `cargo run -p test-pattern-generator` from `src/`. Tests that select an
/// image through a `source` variable name it by relative path in their sidecar
/// json5 instead (the runner pins the crate root as the working directory).
pub(crate) fn horizontal_pattern() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test-images/test_pattern_horizontal.png")
}

/// Every non-`mod.rs` file stem under `irgraph_tests/`. `tests()` compares this
/// against the registered specs to catch a test file that was never added to an
/// `irgraph_tests!` list.
fn all_source_file_stems() -> Vec<String> {
    let mut stems = Vec::new();
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src/irgraph_tests")];
    while let Some(dir) = dirs.pop() {
        let entries = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("read dir entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if stem != "mod" {
                    stems.push(stem.to_owned());
                }
            }
        }
    }
    stems
}
