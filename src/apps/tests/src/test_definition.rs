//! Defines a test to run

use crate::Result;
use compiler_backend::ir::IrGraph;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};
use utils::ImageSize;
use variables::prelude::VariableId;

pub struct TestDefinition {
    /// File for `--file` / `--ignore-file`
    /// This is NOT the name to use for the output reference image. Use name() instead.
    // TODO(tests) make the doc comment true ^^^^^^
    pub file: String,
    /// Folder for `--folder` / `--ignore-folder`, "/"-separated.
    /// Shared namespace across kinds (so `--folder failing` matches both);
    pub folder: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Cases to render (resolution + frames + variable overrides). Per-case
    /// variation is applied to the blackboard at render time, not by rebuilding
    /// the graph - so `build_irgraph` is called once and reused for every case.
    pub test_cases: Vec<TestCase>,
    pub build_irgraph: Box<dyn Fn() -> Result<IrGraph>>,
}

/// One snapshot test case: resolution, the frames to capture, and any variable
/// overrides applied before rendering. Shared by ISF tests (loaded from a sidecar
/// `.json5`) and graph tests (built in Rust). See `run` for how it's used.
#[derive(Deserialize, Debug, Clone)]
pub struct TestCase {
    /// Goes into the reference image filename (`{test_name}-{case_name}.png`
    /// when present; falls back to `{test_name}-case{idx}.png` otherwise).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_frames")]
    pub frames: Vec<u32>,
    #[serde(default)]
    pub variables: HashMap<VariableId, serde_json::Value>,
}

fn default_width() -> u32 {
    128
}

fn default_height() -> u32 {
    96
}

fn default_frames() -> Vec<u32> {
    vec![0]
}

impl Default for TestCase {
    fn default() -> Self {
        Self {
            name: None,
            width: default_width(),
            height: default_height(),
            frames: default_frames(),
            variables: HashMap::new(),
        }
    }
}

impl TestDefinition {
    pub fn name(&self, case: Option<&str>) -> String {
        format!("{}|{:?}", self.file, self.kind)
    }

    /// True if any segment of `folder` is `failing` - ISF tests under
    /// `isf_tests/failing/`, IrGraph tests under `irgraph_tests/failing/`,
    /// future Lua/Python tests with the same convention. Failing tests are
    /// skipped by default and only run when filters explicitly target them.
    pub fn is_in_failing_folder(&self) -> bool {
        self.folder.split('/').any(|segment| segment == "failing")
    }
}

/// Build the case-and-frame stem used everywhere a test needs a stable
/// identity for (test, case, frame). Format:
/// `{test_name}[-{case_id}][-frame{n}]` where:
///
/// - the `-{case_id}` segment is the case's name when set, else `case{idx}`,
///   and is OMITTED when the test has exactly one case AND that case is
///   unnamed (no need to disambiguate)
/// - the `-frame{n}` segment is OMITTED when the case's `frames` is just
///   `[0]` (the implicit single-frame default), or when `frame` is `None`
///   (used for failure results produced before any frame ran)
pub(super) fn full_test_case_name(
    test_name: &str,
    test_case_index: usize,
    test_case: &TestCase,
    is_single_unnamed_case: bool,
    frame: Option<u32>,
) -> String {
    let mut stem = test_name.to_owned();
    if !is_single_unnamed_case {
        match &test_case.name {
            Some(name) => stem.push_str(&format!("-{name}")),
            None => stem.push_str(&format!("-case{test_case_index}")),
        }
    }
    if let Some(frame) = frame
        && test_case.frames.as_slice() != [0]
    {
        stem.push_str(&format!("-frame{frame}"));
    }
    stem
}

/// True iff `filename` is a reference image belonging to test `test_name`,
/// regardless of which case or frame it was generated for. Recognises the
/// `{test_name}.png` and `{test_name}-<case_id and/or frame>.png` forms
/// structurally, WITHOUT consulting the current test cases - so a ref left
/// behind by a removed or renamed case is still recognised as belonging to
/// this test, and thus reported as stale (or cleaned up in `--update-refs`).
fn is_reference_file_for_test(file_name: &str, test_name: &str) -> bool {
    // Test names are snake_case (no `-`), so a leading `-` right after the prefix
    // is always our own case/frame separator, never a sibling test whose name
    // happens to share this prefix.
    let Some(rest) = file_name.strip_prefix(test_name) else {
        return false;
    };
    // Bare `{test_name}.png` (single unnamed default case), or
    // `{test_name}-...png` carrying a case id and/or `-frame{n}` segment.
    rest == ".png"
        || rest
            .strip_prefix('-')
            .is_some_and(|after_dash| after_dash.ends_with(".png"))
}

pub(super) fn remove_reference_files(
    dir: &Path,
    test: &TestDefinition,
    on_error: impl Fn(&Path, std::io::Error),
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|file_name| is_reference_file_for_test(file_name, &test.file))
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            on_error(&entry.path(), e);
        }
    }
}

pub(super) fn find_stale_references(
    test_name: &str,
    test_cases: &[TestCase],
    reference_dir: &Path,
) -> Option<Vec<String>> {
    if !reference_dir.exists() {
        return None;
    }

    let is_single_unnamed_case = test_cases.len() == 1 && test_cases[0].name.is_none();
    let expected: HashSet<String> = test_cases
        .iter()
        .enumerate()
        .flat_map(|(case_index, test_case)| {
            test_case.frames.iter().map(move |&frame| {
                format!(
                    "{}.png",
                    full_test_case_name(
                        test_name,
                        case_index,
                        test_case,
                        is_single_unnamed_case,
                        Some(frame),
                    )
                )
            })
        })
        .collect();

    let entries = std::fs::read_dir(reference_dir).ok()?;
    let stale: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if is_reference_file_for_test(&name, test_name) && !expected.contains(&name) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    if stale.is_empty() { None } else { Some(stale) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        // Bare single-case, named case, indexed case, and frame variants.
        assert!(is_reference_file_for_test("load_image.png", "load_image"));
        assert!(is_reference_file_for_test("resize-fit_x.png", "resize"));
        assert!(is_reference_file_for_test("resize-case1.png", "resize"));
        assert!(is_reference_file_for_test(
            "resize-case2-frame10.png",
            "resize"
        ));
        assert!(is_reference_file_for_test(
            "game_of_life-frame50.png",
            "game_of_life"
        ));
        assert!(is_reference_file_for_test(
            "resize-fit_x-frame3.png",
            "resize"
        ));
    }

    #[test]
    fn is_reference_for_test_recognises_renamed_or_removed_case() {
        // The whole point of going through the filename structurally rather than
        // the current test cases: a ref left over from a case that was renamed or
        // deleted must still be claimed, so it gets flagged stale / cleaned up.
        assert!(is_reference_file_for_test(
            "resize-old_case_name.png",
            "resize"
        ));
    }

    #[test]
    fn is_reference_for_test_does_not_claim_a_sibling_test() {
        // `foo` must not swallow `foo_bar`'s refs just because it's a name prefix:
        // a sibling's name continues with snake_case chars, never our `-` separator.
        assert!(!is_reference_file_for_test("foo_bar.png", "foo"));
        assert!(!is_reference_file_for_test("foo_bar-case.png", "foo"));
        assert!(!is_reference_file_for_test("foobar.png", "foo"));
        // And an unrelated file is rejected outright.
        assert!(!is_reference_file_for_test("unrelated.png", "foo"));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, EnumIter, EnumString, Display)]
pub enum Kind {
    #[strum(serialize = "isf")]
    Isf,
    #[strum(serialize = "shadertoy")]
    Shadertoy,
    #[strum(serialize = "irgraph")]
    IrGraph,
}

impl Kind {
    pub fn tests(self) -> Vec<TestDefinition> {
        match self {
            Kind::Isf => crate::isf_tests::tests(),
            Kind::Shadertoy => crate::shadertoy_tests::tests(),
            Kind::IrGraph => crate::irgraph_tests::tests(),
        }
    }

    /// Parse a `--kind` CLI argument
    pub fn from_arg(arg: &str) -> Result<Self> {
        arg.parse().map_err(|_| {
            format!(
                "unknown test kind '{arg}'. Use one of: {}",
                Self::accepted_args()
            )
        })
    }

    /// The `--kind` values, comma-joined and quoted ('isf', 'shadertoy', ...`)
    pub fn accepted_args() -> String {
        Kind::iter()
            .map(|kind| format!("'{kind}'"))
            .collect::<Vec<_>>()
            .join(", ")
    }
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
