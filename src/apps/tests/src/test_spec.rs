//! The converged test description the runner executes, plus the run-mode and
//! result vocabulary shared across `discovery` and `run`. Both ISF and IrGraph
//! tests collapse to a single `TestSpec` at discovery, so the runner treats
//! every test uniformly - no per-kind branching.

use crate::Result;
use crate::image_comparison::ComparisonTolerance;
use crate::test_config_json::TestCase;
use compiler_backend::ir::IrGraph;
use std::path::Path;
use std::time::Duration;
use utils::ImageSize;

/// One discovered test, ready to run. Both ISF and IrGraph tests converge to
/// this single form at discovery, so the runner treats every test uniformly -
/// no per-kind branching. Each carries its cases (loaded eagerly from the
/// sidecar JSON5) and a `build` closure that produces the graph: ISF's closure
/// captures the `.fs` path and compiles it, IrGraph's wraps the Rust builder.
pub struct TestSpec {
    /// File name as it appears in reference image filenames and CLI `--file`
    /// filters. snake_case, unique across every discovered test (all tests
    /// share the same `refs/` directory).
    pub file: String,
    /// Folder for `--folder` / `--ignore-folder` matching, "/"-separated.
    /// Shared namespace across kinds (so `--folder failing` matches both);
    /// `kind` is the orthogonal axis.
    pub folder: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Cases to render (resolution + frames + variable overrides). Per-case
    /// variation is applied to the blackboard at render time, not by rebuilding
    /// the graph - so `build` is called once and reused for every case.
    pub test_cases: Vec<TestCase>,
    /// Produces the graph. Boxed because the two kinds capture different state
    /// (ISF captures its path, IrGraph is a bare fn), so they can't share a
    /// concrete type in one `Vec`.
    pub build: Box<dyn Fn() -> Result<IrGraph>>,
}

impl TestSpec {
    /// True if any segment of `folder` is `failing` - ISF tests under
    /// `isf_tests/failing/`, IrGraph tests under `irgraph_tests/failing/`,
    /// future Lua/Python tests with the same convention. Failing tests are
    /// skipped by default and only run when filters explicitly target them.
    pub fn is_in_failing_folder(&self) -> bool {
        self.folder.split('/').any(|segment| segment == "failing")
    }
}

/// Test kind, the variant axis behind `--kind`. ISF tests live under
/// `isf_tests/` and compile through the shader pipeline; IrGraph tests
/// are Rust-defined builders under `irgraph_tests/`. CLI accepts the
/// short forms (`isf`, `irgraph`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Isf,
    Shadertoy,
    IrGraph,
}

impl Kind {
    /// Parse a `--kind` CLI argument. Returns an `Err` with a user-facing
    /// message when the value isn't recognised.
    pub fn from_arg(arg: &str) -> Result<Self> {
        match arg {
            "isf" => Ok(Kind::Isf),
            "shadertoy" => Ok(Kind::Shadertoy),
            "irgraph" => Ok(Kind::IrGraph),
            other => Err(format!(
                "unknown test kind '{other}'. Use one of: 'isf', 'irgraph'"
            )),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum RunMode {
    /// Run tests and compare against existing references. Error if a reference is missing.
    Compare,
    /// Overwrite all reference images with current output.
    UpdateAll,
    /// Only process tests whose reference images are missing. Skip tests that already have references.
    CreateMissing,
    /// Render at a custom size and dump to `tmp/` for eyeballing while developing -
    /// no comparison, no reference I/O. Drop the flag to return to normal testing.
    Preview(PreviewSize),
}

/// Requested preview render size. `Scale` multiplies each case's own resolution
/// (keeps aspect ratio); `Resolution` overrides every case to an exact size.
#[derive(Clone, Copy, PartialEq)]
pub enum PreviewSize {
    Scale(f32),
    Resolution(ImageSize),
}

pub struct TestResult {
    /// Same string used as the reference image stem (see `full_test_case_name`):
    /// `{test_name}[-{case_id}][-frame{n}]`. Reused verbatim for CLI output
    /// so what you see in the terminal matches the filename on disk.
    pub full_test_case_name: String,
    pub outcome: TestOutcome,
    /// Time spent in `runtime.render()` for this frame (only measured in benchmark mode).
    pub render_duration: Option<Duration>,
}

pub enum TestOutcome {
    /// Comparison ran and met the SSIM threshold.
    Passed {
        ssim: f64,
    },
    /// Either an SSIM mismatch or any other failure (render/IO/compile error message).
    Failed(String),
    MissingReference,
    ReferenceCreated,
    /// Rendered to `tmp/` for eyeballing (preview mode); not compared.
    Preview {
        rendered_size: ImageSize,
    },
}

#[derive(Default)]
pub struct TestsSummary {
    pub passed: u32,
    pub failed: u32,
    pub missing_references: u32,
    pub references_created: u32,
}

impl TestsSummary {
    pub fn record(&mut self, result: &TestResult) {
        match &result.outcome {
            TestOutcome::Passed { .. } => self.passed += 1,
            TestOutcome::Failed(_) => self.failed += 1,
            TestOutcome::MissingReference => self.missing_references += 1,
            TestOutcome::ReferenceCreated => self.references_created += 1,
            TestOutcome::Preview { .. } => {}
        }
    }
}

/// Configuration shared by every layer of a test run. Built once in `main` and
/// threaded by reference through `run_all_tests` -> `run_test` ->
/// `run_single_test_case`. Leaf comparison helpers take only the fields they
/// need (`tmp_dir`, `tolerance`) rather than the whole config.
///
/// `reference_override_dir` is checked before `reference_dir`: if a per-test
/// override reference exists in that folder, the runner uses it; otherwise it
/// falls back to `reference_dir`. CI uses this to keep a sparse set of
/// lavapipe-specific override references on top of the primary dev-GPU
/// references (only shaders that genuinely differ between renderers).
pub struct TestRunConfig<'a> {
    pub reference_dir: &'a Path,
    pub reference_override_dir: Option<&'a Path>,
    pub tmp_dir: &'a Path,
    pub run_mode: RunMode,
    pub verbose: bool,
    pub benchmark: bool,
    pub tolerance: ComparisonTolerance,
}
