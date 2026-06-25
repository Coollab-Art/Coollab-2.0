//! Defines a test to run

use crate::Result;
use compiler_backend::ir::IrGraph;
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};
use utils::ImageSize;
use variables::prelude::VariableId;

pub struct TestDefinition {
    /// File for `--file` / `--ignore-file`
    /// This is NOT the name to use for the output reference image. Use ref_file_name() instead.
    pub file: String,
    /// Folder for `--folder` / `--ignore-folder`, "/"-separated.
    pub folder: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Cases to render (resolution + frames + variable overrides). Per-case
    /// variation is applied to the blackboard at render time, not by rebuilding
    /// the graph - so `build_irgraph` is called once and reused for every case.
    pub test_cases: Vec<TestCase>,
    pub build_irgraph: Box<dyn Fn() -> Result<IrGraph>>,
}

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

pub fn is_in_failing_folder(def: &TestDefinition) -> bool {
    def.folder.split('/').any(|segment| segment == "failing")
}

pub fn ref_file_name(def: &TestDefinition, test_case_index: usize, frame: Option<u32>) -> String {
    let test_case = &def.test_cases[test_case_index];

    let mut res = def.file.to_owned();
    match &test_case.name {
        Some(name) => res.push_str(&format!("-{name}")),
        None => {
            if def.test_cases.len() > 1 {
                res.push_str(&format!("-case{test_case_index}"));
            }
        }
    }
    if let Some(frame) = frame
        && test_case.frames.as_slice() != [0]
    {
        res.push_str(&format!("-frame{frame}"));
    }
    res.push_str(&format!("-{}-{}", def.kind.to_string(), def.folder));
    res
}

/// This is matched structurally, WITHOUT consulting the current test cases -
/// so a ref left behind by a removed or renamed case is still recognised as
/// belonging to this test, and thus reported as stale (or cleaned up in
/// `--update-refs`).
pub fn is_reference_file_for_test(def: &TestDefinition, filename: &str) -> bool {
    // Test names are snake_case (no `-`), so`-` are always the separators we added between file name, folder name etc
    let stem = filename.strip_suffix(".png").unwrap_or(filename);
    let parts = stem.split('-').collect::<Vec<&str>>();
    matches!(parts.as_slice(), [file, .., kind, folder] if *file == def.file && *kind == def.kind.to_string() && *folder == def.folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal definition for matcher tests: only `file`/`kind`/`folder` are
    /// read by `is_reference_file_for_test`.
    fn test_def(file: &str, kind: Kind, folder: &str) -> TestDefinition {
        TestDefinition {
            file: file.to_owned(),
            folder: folder.to_owned(),
            kind,
            test_cases: Vec::new(),
            build_irgraph: Box::new(|| unreachable!("not used by is_reference_file_for_test")),
        }
    }

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        // Bare single-case, named case, indexed case, frame, and empty-folder variants.
        let load_image = test_def("load_image", Kind::IrGraph, "atomic");
        assert!(is_reference_file_for_test(
            &load_image,
            "load_image-irgraph-atomic.png"
        ));

        let resize = test_def("resize", Kind::IrGraph, "complex");
        assert!(is_reference_file_for_test(
            &resize,
            "resize-fit_x-irgraph-complex.png"
        ));
        assert!(is_reference_file_for_test(
            &resize,
            "resize-case1-irgraph-complex.png"
        ));
        assert!(is_reference_file_for_test(
            &resize,
            "resize-case2-frame10-irgraph-complex.png"
        ));
        assert!(is_reference_file_for_test(
            &resize,
            "resize-fit_x-frame3-irgraph-complex.png"
        ));

        // Empty folder: the form is `file-kind-.png`.
        let root = test_def("foo", Kind::Isf, "");
        assert!(is_reference_file_for_test(&root, "foo-isf-.png"));
    }

    #[test]
    fn is_reference_for_test_recognises_renamed_or_removed_case() {
        // The whole point of going through the filename structurally rather than
        // the current test cases: a ref left over from a case that was renamed or
        // deleted must still be claimed, so it gets flagged stale / cleaned up.
        let resize = test_def("resize", Kind::IrGraph, "complex");
        assert!(is_reference_file_for_test(
            &resize,
            "resize-old_case_name-irgraph-complex.png"
        ));
    }

    #[test]
    fn is_reference_for_test_does_not_claim_a_mismatched_test() {
        let foo = test_def("foo", Kind::IrGraph, "atomic");

        // `foo` must not swallow `foo_bar`'s refs just because it's a name prefix:
        // a sibling's name continues with snake_case chars, never our `-` separator.
        assert!(!is_reference_file_for_test(
            &foo,
            "foo_bar-irgraph-atomic.png"
        ));
        assert!(!is_reference_file_for_test(
            &foo,
            "foobar-irgraph-atomic.png"
        ));

        // Right test, wrong kind or wrong folder.
        assert!(!is_reference_file_for_test(&foo, "foo-isf-atomic.png"));
        assert!(!is_reference_file_for_test(&foo, "foo-irgraph-complex.png"));

        // Unrelated file with too few segments.
        assert!(!is_reference_file_for_test(&foo, "unrelated.png"));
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
    pub ref_file_name: String,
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
