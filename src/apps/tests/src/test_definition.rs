//! Defines a test to run

use crate::Result;
use crate::test_kind::Kind;
use compiler::data_graph::ErasedDataNode;
use serde::Deserialize;
use std::collections::HashMap;
use utils::number_of_digits;
use variables::prelude::VariableId;

pub struct TestDef {
    /// File for `--file` / `--ignore-file`
    /// This is NOT the name to use for the output reference image. Use ref_file_name() instead.
    pub file: String,
    /// The group the test lives in, for `--folder` / `--ignore-folder`. Always a
    /// single path segment: tests are exactly `<kind>_tests/<group>/<test>` deep.
    pub folder: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Cases to render (resolution + frames + variable overrides). Per-case
    /// variation is applied to the blackboard at render time, not by rebuilding
    /// the graph - so `build_node` is called (and compiled) once and the
    /// resulting desc is reused for every case.
    pub test_cases: Vec<TestCase>,
    /// The test's root node. Its signature is the test's signature: the runner
    /// compiles it as one compilation unit, exactly like a gated container body.
    pub build_node: Box<dyn Fn() -> Result<Box<dyn ErasedDataNode>>>,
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
    /// Minimum SSIM this case must reach to pass. `None` falls back to
    /// `DEFAULT_SSIM`. Loosen it for a case whose render legitimately drifts
    /// across platforms in a way SSIM over-penalizes while the visual difference is still imperceptible (e.g. gaussian blur).
    #[serde(default)]
    pub ssim: Option<f64>,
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
            ssim: None,
        }
    }
}

impl TestDef {
    pub fn is_in_failing_group(&self) -> bool {
        self.folder == "failing"
    }

    /// How to name this test in output: `<test>-<kind>-<group>`, i.e. its whole
    /// identity. The bare `file` is only unique by luck - two kinds or two groups
    /// may hold a test of the same name - so anything a reader has to tell apart
    /// uses this. It is deliberately the same shape as `ref_file_name` (which adds
    /// the case and frame in the middle), so a line in the output and a file in
    /// `refs/` read as obviously the same test.
    pub fn label(&self) -> String {
        format!("{}-{}-{}", self.file, self.kind, self.folder)
    }

    pub fn ref_file_name(&self, test_case_index: usize, frame: Option<u32>) -> String {
        let test_case = &self.test_cases[test_case_index];

        let mut res = self.file.to_owned();
        match &test_case.name {
            Some(name) => res.push_str(&format!("-{name}")),
            None => {
                if self.test_cases.len() > 1 {
                    res.push_str(&format!("-case{test_case_index}"));
                }
            }
        }
        if let Some(frame) = frame
            && test_case.frames.as_slice() != [0]
        {
            // Left-pad so all the refs of a given case have the same number of digits and properly sort alphabetically
            let digits = number_of_digits(test_case.frames.iter().max().copied().unwrap_or(0));
            res.push_str(&format!("-frame{frame:0digits$}"));
        }
        res.push_str(&format!("-{}-{}", self.kind, self.folder));
        res
    }

    /// This is matched structurally, WITHOUT consulting the current test cases so a ref left behind by a removed or renamed case is still recognised as belonging to this test.
    /// Can accept a filename either with or without an extension (eg .png)
    pub fn is_ref_file(&self, filename: &str) -> bool {
        // Test names are snake_case (no `-`), so`-` is always the separator we added between file name, folder name etc
        let stem = filename.rsplit_once('.').map_or(filename, |(left, _)| left);
        let parts = stem.split('-').collect::<Vec<&str>>();
        matches!(parts.as_slice(), [file, .., kind, folder] if *file == self.file && *kind == self.kind.to_string() && *folder == self.folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal definition for matcher tests: only `file`/`kind`/`folder` are read by `is_ref_file`.
    fn test_def(file: &str, kind: Kind, folder: &str) -> TestDef {
        TestDef {
            file: file.to_owned(),
            folder: folder.to_owned(),
            kind,
            test_cases: Vec::new(),
            build_node: Box::new(|| unreachable!("not used by is_ref_file")),
        }
    }

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        let load_image = test_def("load_image", Kind::Graph, "atomic");
        assert!(load_image.is_ref_file("load_image-graph-atomic.png"));

        let resize = test_def("resize", Kind::Graph, "complex");
        assert!(resize.is_ref_file("resize-fit_x-graph-complex.png"));
        assert!(resize.is_ref_file("resize-case1-graph-complex.png"));
        assert!(resize.is_ref_file("resize-case2-frame10-graph-complex.png"));
        assert!(resize.is_ref_file("resize-fit_x-frame3-graph-complex.png"));
    }

    #[test]
    fn is_reference_for_test_does_not_claim_a_mismatched_test() {
        let foo = test_def("foo", Kind::Graph, "atomic");

        // `foo` must not swallow `foo_bar`'s refs just because it's a name prefix:
        // a sibling's name continues with snake_case chars, never our `-` separator.
        assert!(!foo.is_ref_file("foo_bar-graph-atomic.png"));
        assert!(!foo.is_ref_file("foobar-graph-atomic.png"));

        // Right file name, wrong kind or wrong folder.
        assert!(!foo.is_ref_file("foo-isf-atomic.png"));
        assert!(!foo.is_ref_file("foo-graph-complex.png"));

        // Unrelated file with too few segments.
        assert!(!foo.is_ref_file("unrelated.png"));
    }
}
