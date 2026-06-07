//! Each test is a Rust function that builds a `RuntimeGraphDesc` directly
//! via the runtime_desc builder API. Design rationale and rejected
//! alternatives in `80-Runtime Graph Snapshot Tests.md`.

mod atomic;
mod complex;
mod failing;

use crate::test_config_json::{load_test_cases, TestCase};
use crate::Result;
use compiler::system_variables::add_system_variables;
use runtime_desc::prelude::RuntimeGraphDesc;
use std::path::{Path, PathBuf};

/// Hand-registered (not auto-discovered like ISF): concatenates each
/// submodule's `tests()` aggregator.
pub fn all_runtime_graph_tests() -> Vec<RuntimeGraphTestSpec> {
    let mut all = Vec::new();
    all.extend(atomic::tests());
    all.extend(complex::tests());
    all.extend(failing::tests());
    all
}

/// Declare every runtime graph test under a folder in one go. Each listed
/// `$module` is a `.rs` file beside the invoking `mod.rs`, expected to expose a
/// builder with the fixed signature
/// `pub fn test() -> Result<RuntimeGraphDesc>`. Each spec's `file`/`folder` is
/// derived from the file's compile-time module path. If a `<test_name>.json5`
/// sits next to the source file, it's loaded as the test cases (same convention
/// as ISF); cases vary purely by the variable overrides they apply, so the
/// graph is built once and reused for all of them.
///
/// ```ignore
/// // atomic/mod.rs
/// runtime_graph_tests!(load_image, resize_image);
///
/// // atomic/load_image.rs
/// pub fn test() -> Result<RuntimeGraphDesc> {
///     // build the graph
/// }
/// ```
#[macro_export]
macro_rules! runtime_graph_tests {
    ($($module:ident),* $(,)?) => {
        $(
            mod $module;
        )*
        pub fn tests() -> Vec<$crate::rtgraph_tests::RuntimeGraphTestSpec> {
            vec![
                $(
                    $crate::rtgraph_tests::RuntimeGraphTestSpec::new(
                        concat!(module_path!(), "::", stringify!($module)),
                        $module::test,
                    ),
                )*
            ]
        }
    };
}

/// Describes one runtime graph snapshot test. `file` ends up in the reference
/// image filename and is what `--file` matches against (and matches the actual
/// `.rs` file on disk); `folder` is what `--folder` matches against (and
/// matches an actual folder on disk). Construct via `new` from `module_path!()`
/// so a test's `file` and `folder` are derived from the source layout - no
/// per-test duplication of metadata already encoded in the file system.
pub struct RuntimeGraphTestSpec {
    /// snake_case, must be unique across every test the runner discovers
    /// (this matters because all tests share the same `refs/` directory).
    pub file: &'static str,
    /// Folder path for `--folder` filter matching, "/"-separated. Matches
    /// the actual folder layout under `rtgraph_tests/`: crate name AND
    /// the kind module (`rtgraph_tests`) are both dropped from the
    /// module path, so a test in `rtgraph_tests::atomic::load_image`
    /// ends up with folder "atomic". Symmetric with ISF's `relative_dir`
    /// (also "atomic", "failing", ...) so `--folder failing` matches both
    /// kinds uniformly. To narrow by kind use `--kind isf` / `--kind rtgraph`.
    pub folder: String, // not &'static str: multi-segment paths splice `::` -> `/` needs to allocate
    /// One entry per case to render. Loaded from a sidecar `<name>.json5`
    /// next to the Rust source if present, otherwise a single 128x96 frame
    /// at index 0 with no variable overrides.
    pub test_cases: Vec<TestCase>,
    /// Produces the graph. Called once and reused for every case; per-case
    /// variation comes from the variable overrides applied to the blackboard,
    /// not from rebuilding the graph (mirrors the ISF model).
    pub build: fn() -> Result<RuntimeGraphDesc>,
}

impl RuntimeGraphTestSpec {
    /// Build a spec by deriving `file` and `folder` from `module_path!()` at
    /// the call site. For a test in `rtgraph_tests::atomic::load_image`,
    /// this gives `file = "load_image"` and `folder = "atomic"`. Use this
    /// instead of constructing the struct literally so file names stay the
    /// single source of truth for test identity.
    pub fn new(module_path: &'static str, build: fn() -> Result<RuntimeGraphDesc>) -> Self {
        let mut segments: Vec<&str> = module_path.split("::").collect();
        let file = segments.pop().unwrap_or(module_path);
        if !segments.is_empty() {
            segments.remove(0); // drop the crate name (e.g. "tests")
        }
        if !segments.is_empty() {
            segments.remove(0); // drop the kind module (e.g. "rtgraph_tests")
        }
        // What's left is the in-kind folder path: "atomic", "complex",
        // "failing", "atomic/subfolder", etc. - symmetric with ISF's
        // relative_dir, so `--folder failing` matches both kinds uniformly.
        let folder = segments.join("/");

        // Optional sidecar config next to the source file, e.g.
        //   src/rtgraph_tests/atomic/load_image.json5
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

        Self {
            file,
            folder,
            test_cases,
            build,
        }
    }
}

/// Path to the sidecar JSON5 config for a test, derived from its
/// `module_path!()`. Convention: file modules under `src/` map 1:1 to the
/// module path, so `tests::rtgraph_tests::atomic::load_image` lives at
/// `<crate-root>/src/rtgraph_tests/atomic/load_image.rs` and its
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
/// requires on every blackboard. Use this instead of `RuntimeGraphDesc::default()`
/// in graph builders - missing the system variables surfaces as a runtime
/// panic, not a test failure.
///
/// HACK(Variables) We know it's clunky: `add_system_variables` is a workaround until the
/// Variables / Blackboard design is settled. The runtime panicking on a
/// missing built-in variable means "produce a runtime graph" is a two-step
/// dance (allocate the struct + register the well-known vars) instead of
/// one. See `Variable.md` / `Blackboard.md` in the vault for the ongoing
/// design and why we haven't converged on a cleaner constructor yet.
pub fn new_graph() -> RuntimeGraphDesc {
    let mut graph = RuntimeGraphDesc::default();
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

/// Every non-`mod.rs` file stem under `rtgraph_tests/`. The discovery check
/// compares this against the registered specs to catch a test file that was
/// never added to a `runtime_graph_tests!` list.
pub fn all_rtgraph_source_file_stems() -> Vec<String> {
    let mut stems = Vec::new();
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src/rtgraph_tests")];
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
