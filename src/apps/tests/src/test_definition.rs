//! Defines a test to run

use crate::Result;
use crate::test_kind::Kind;
use compiler::data_graph::ErasedDataNode;
use serde::Deserialize;
use std::collections::HashMap;
use utils::number_of_digits;
use variables::prelude::VariableId;

pub struct TestDef {
    /// The test's name, what `--test` / `--ignore-test` match.
    /// This is NOT the name to use for the output reference image. Use ref_file_name() instead.
    pub name: String,
    /// The group the test lives in, for `--group` / `--ignore-group`. Always a
    /// single path segment: tests are exactly `<kind>_tests/<group>/<test>` deep.
    pub group: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Variants to render (resolution + frames + variable overrides). Per-variant
    /// variation is applied to the blackboard at render time, not by rebuilding
    /// the graph - so `build_node` is called (and compiled) once and the
    /// resulting desc is reused for every variant.
    pub variants: Vec<Variant>,
    /// The test's root node. Its signature is the test's signature: the runner
    /// compiles it as one compilation unit, exactly like a gated container body.
    pub build_node: Box<dyn Fn() -> Result<Box<dyn ErasedDataNode>>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Variant {
    /// Goes into the reference image filename (`{test_name}-{variant_name}.png`
    /// when present; falls back to `{test_name}-variant{idx}.png` otherwise).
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
    /// Minimum SSIM this variant must reach to pass. `None` falls back to
    /// `DEFAULT_SSIM`. Loosen it for a variant whose render legitimately drifts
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

impl Default for Variant {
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
        self.group == "failing"
    }

    /// How to name this test in output: `<test>-<kind>-<group>`, i.e. its whole
    /// identity. The bare `name` is only unique by luck - two kinds or two groups
    /// may hold a test of the same name - so anything a reader has to tell apart
    /// uses this. It is deliberately the same shape as `ref_file_name` (which adds
    /// the variant and frame in the middle), so a line in the output and a file in
    /// `refs/` read as obviously the same test.
    pub fn label(&self) -> String {
        format!("{}-{}-{}", self.name, self.kind, self.group)
    }

    pub fn ref_file_name(&self, variant_index: usize, frame: Option<u32>) -> String {
        let variant = &self.variants[variant_index];

        let mut res = self.name.to_owned();
        match &variant.name {
            Some(name) => res.push_str(&format!("-{name}")),
            None => {
                if self.variants.len() > 1 {
                    res.push_str(&format!("-variant{variant_index}"));
                }
            }
        }
        if let Some(frame) = frame
            && variant.frames.as_slice() != [0]
        {
            // Left-pad so all the refs of a given variant have the same number of digits and properly sort alphabetically
            let digits = number_of_digits(variant.frames.iter().max().copied().unwrap_or(0));
            res.push_str(&format!("-frame{frame:0digits$}"));
        }
        res.push_str(&format!("-{}-{}", self.kind, self.group));
        res
    }

    /// This is matched structurally, WITHOUT consulting the current variants so a ref left behind by a removed or renamed variant is still recognised as belonging to this test.
    /// Can accept a filename either with or without an extension (eg .png)
    pub fn is_ref_file(&self, filename: &str) -> bool {
        // Test names are snake_case (no `-`), so`-` is always the separator we added between test name, group name etc
        let stem = filename.rsplit_once('.').map_or(filename, |(left, _)| left);
        let parts = stem.split('-').collect::<Vec<&str>>();
        matches!(parts.as_slice(), [name, .., kind, group] if *name == self.name && *kind == self.kind.to_string() && *group == self.group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal definition for matcher tests: only `name`/`kind`/`group` are read by `is_ref_file`.
    fn test_def(name: &str, kind: Kind, group: &str) -> TestDef {
        TestDef {
            name: name.to_owned(),
            group: group.to_owned(),
            kind,
            variants: Vec::new(),
            build_node: Box::new(|| unreachable!("not used by is_ref_file")),
        }
    }

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        let load_image = test_def("load_image", Kind::Graph, "atomic");
        assert!(load_image.is_ref_file("load_image-graph-atomic.png"));

        let resize = test_def("resize", Kind::Graph, "complex");
        assert!(resize.is_ref_file("resize-fit_x-graph-complex.png"));
        assert!(resize.is_ref_file("resize-variant1-graph-complex.png"));
        assert!(resize.is_ref_file("resize-variant2-frame10-graph-complex.png"));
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
