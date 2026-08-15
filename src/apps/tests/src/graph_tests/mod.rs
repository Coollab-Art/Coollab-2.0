//! Each test is a Rust function that builds a node - usually a `DataGraph` -
//! via the `compiler::ir` builder API. The runner puts it through
//! `ir::compile` as one compilation unit, so a test's pins and outputs are its
//! signature. Design rationale and rejected alternatives in
//! `80-Runtime Graph Snapshot Tests.md`.

mod atomic;
mod complex;
mod compute;
mod failing;
mod renderer_3d;

use crate::Result;
use crate::load_test_cases::load_test_cases;
use crate::test_definition::TestDef;
use crate::test_kind::Kind;
use compiler::data_graph::ErasedDataNode;
use std::path::{Path, PathBuf};

/// The graph kind's whole public surface: concatenates each submodule's
/// hand-registered `tests()` aggregator (no auto-discovery like ISF), then
/// verifies every `.rs` file on disk is actually registered.
pub fn tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    all.extend(atomic::tests());
    all.extend(complex::tests());
    all.extend(compute::tests());
    all.extend(failing::tests());
    all.extend(renderer_3d::tests());
    verify_all_files_registered(&all)?;
    Ok(all)
}

/// Errors if a `.rs` file under `graph_tests/` isn't registered as a test -
/// the convention is that every non-`mod.rs` file there is a graph test, and an
/// unregistered one (missing from its `graph_tests!` list) never runs.
fn verify_all_files_registered(tests: &[TestDef]) -> Result<()> {
    let registered: std::collections::HashSet<&str> =
        tests.iter().map(|test| test.file.as_str()).collect();
    let unregistered: Vec<String> = all_source_file_stems()
        .into_iter()
        .filter(|stem| !registered.contains(stem.as_str()))
        .collect();
    if !unregistered.is_empty() {
        return Err(format!(
            "graph test file(s) on disk are not registered and will never run: {}.\n  Add each to the `graph_tests!(...)` list in its folder's mod.rs.",
            unregistered.join(", ")
        )
        .into());
    }
    Ok(())
}

/// Declare every graph test under a group in one go. Each listed `$module` is a
/// `.rs` file beside the invoking `mod.rs` - or a folder holding a `mod.rs`, once
/// the test needs a second file - expected to expose a builder with the fixed
/// signature `pub fn test() -> Result<Box<dyn ErasedDataNode>>`. Each test's
/// `file`/`folder` is derived from the compile-time module path, which is the same
/// either way. A folder-form test's `config.json5` is loaded as its test cases
/// (the same layout every other kind uses, see `test_discovery`); cases vary
/// purely by the variable overrides they apply, so the graph is built once and
/// reused for all of them.
///
/// ```ignore
/// // atomic/mod.rs
/// graph_tests!(load_image, resize_image);
///
/// // atomic/load_image.rs
/// pub fn test() -> Result<Box<dyn ErasedDataNode>> {
///     // build the graph
/// }
/// ```
#[macro_export]
macro_rules! graph_tests {
    ($($module:ident),* $(,)?) => {
        $(
            mod $module;
        )*
        pub fn tests() -> Vec<$crate::test_definition::TestDef> {
            vec![
                $(
                    $crate::graph_tests::test_def(
                        concat!(module_path!(), "::", stringify!($module)),
                        $module::test,
                    ),
                )*
            ]
        }
    };
}

/// Build the `TestDef` for one graph test, deriving `file` and
/// `folder` from `module_path!()` at the call site. For a test in
/// `graph_tests::atomic::load_image`, this gives `file = "load_image"` and
/// `folder = "atomic"` - the source layout is the single source of truth for
/// test identity, no per-test duplication. The crate name and the kind module
/// (`graph_tests`) are dropped, leaving an in-kind folder symmetric with
/// ISF's so `--folder failing` matches both kinds uniformly.
pub fn test_def(
    module_path: &'static str,
    build: fn() -> Result<Box<dyn ErasedDataNode>>,
) -> TestDef {
    let mut segments: Vec<&str> = module_path.split("::").collect();
    let file = segments.pop().unwrap_or(module_path).to_owned();
    if !segments.is_empty() {
        segments.remove(0); // drop the crate name (e.g. "tests")
    }
    if !segments.is_empty() {
        segments.remove(0); // drop the kind module (e.g. "graph_tests")
    }
    let folder = segments.join("/");

    // A test with cases has two files, so it is a folder holding `mod.rs` and
    // `config.json5` - the same shape every other kind uses (`test_discovery`).
    // `load_test_cases` returns the default single case if the file is
    // absent; only a malformed file panics.
    let json5_path = config_json5_path(module_path);
    let test_cases = load_test_cases(&json5_path).unwrap_or_else(|e| {
        panic!(
            "Failed to load sidecar config '{}': {e}",
            json5_path.display()
        )
    });

    TestDef {
        file,
        folder,
        kind: Kind::Graph,
        test_cases,
        build_node: Box::new(build),
    }
}

/// Path to a test's `config.json5`, derived from its `module_path!()`. File
/// modules under `src/` map 1:1 to the module path, so
/// `tests::graph_tests::atomic::resize_image` is the folder
/// `<crate-root>/src/graph_tests/atomic/resize_image/` (holding `mod.rs`) and its
/// config is `config.json5` inside it. A single-file test has no folder, so the
/// path simply doesn't exist and the default case applies.
fn config_json5_path(module_path: &str) -> PathBuf {
    let mut segments: Vec<&str> = module_path.split("::").collect();
    if !segments.is_empty() {
        segments.remove(0); // drop crate name
    }
    let mut path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for segment in &segments {
        path.push(segment);
    }
    path.join("config.json5")
}

/// Path to the 16:9 procedurally-generated test pattern. Regenerate
/// via `cargo run -p test-pattern-generator` from `src/`. Tests that select an
/// image through a `source` variable name it by relative path in their
/// `config.json5` instead (the runner pins the crate root as the working
/// directory).
pub(crate) fn horizontal_pattern() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test-images/test_pattern_horizontal.png")
}

/// Every non-`mod.rs` file stem under `graph_tests/`. `tests()` compares this
/// against the registered tests to catch a test file that was never added to an
/// `graph_tests!` list.
fn all_source_file_stems() -> Vec<String> {
    let mut stems = Vec::new();
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src/graph_tests")];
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
