//! Defines a test to run

use crate::Result;
use crate::test_kind::Kind;
use compiler::data_graph::ErasedDataNode;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use utils::number_of_digits;
use variables::prelude::VariableId;

pub struct TestDef {
    /// The test's name, what `--test` / `--ignore-test` match.
    /// This is NOT the name to use for the output reference image. Use ref_file_path() instead.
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

    /// How to name this test in output: `<kind>/<group>/<test>`, i.e. its whole
    /// identity, spelled like its refs' path. The bare `name` is only unique by
    /// luck - two kinds or two groups may hold a test of the same name - so
    /// anything a reader has to tell apart uses this. It is deliberately the same
    /// shape as `display_name` (which adds the variant and frame at the end), so a
    /// line in the output and a file in `refs/` read as obviously the same test.
    pub fn label(&self) -> String {
        self.path_name(&self.name)
    }

    /// The one spelling of the path-name rule: `<kind>/<group>/<stem>`.
    fn path_name(&self, stem: &str) -> String {
        format!("{}/{}/{stem}", self.kind, self.group)
    }

    /// Flat name for this test's files in `tmp/`: `<kind>-<group>-<test>`. tmp is
    /// deliberately flat for easy browsing, so the kind and group ride in the
    /// name - up front, mirroring the output lines and sorting the directory by
    /// kind and group.
    pub fn tmp_label(&self) -> String {
        self.flat_name(&self.name)
    }

    /// The one spelling of the flat-name rule: `<kind>-<group>-<stem>`.
    fn flat_name(&self, stem: &str) -> String {
        format!("{}-{}-{stem}", self.kind, self.group)
    }

    /// `<test>[-<variant>][-frame<n>]` - identifies one rendered frame *within*
    /// this test. References use it as their file name (their `ref_dir` carries
    /// the kind and group); anything living in the flat `tmp/` prepends
    /// `<kind>-<group>-` via `tmp_file_stem` instead.
    fn ref_file_stem(&self, variant_index: usize, frame: Option<u32>) -> String {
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
        res
    }

    /// The reference image's file name inside `ref_dir()`: `<stem>.png`.
    pub fn ref_file_name(&self, variant_index: usize, frame: Option<u32>) -> String {
        format!("{}.png", self.ref_file_stem(variant_index, frame))
    }

    /// Where this test's references live, relative to the refs root:
    /// `<kind>/<group>` - mirroring where the test itself lives
    /// (`src/<kind>_tests/<group>/`).
    pub fn ref_dir(&self) -> PathBuf {
        PathBuf::from(self.kind.to_string()).join(&self.group)
    }

    /// The reference image's path relative to the refs root:
    /// `<kind>/<group>/<stem>.png`.
    pub fn ref_file_path(&self, variant_index: usize, frame: Option<u32>) -> PathBuf {
        self.ref_dir()
            .join(self.ref_file_name(variant_index, frame))
    }

    /// What output lines print for one frame: `<kind>/<group>/<stem>`, its
    /// reference's path minus the `.png`.
    pub fn display_name(&self, variant_index: usize, frame: Option<u32>) -> String {
        self.path_name(&self.ref_file_stem(variant_index, frame))
    }

    /// Flat name for one frame's files in `tmp/` (see `tmp_label`):
    /// `<kind>-<group>-<stem>`.
    pub fn tmp_file_stem(&self, variant_index: usize, frame: Option<u32>) -> String {
        self.flat_name(&self.ref_file_stem(variant_index, frame))
    }

    /// Whether `filename` - a file already inside this test's `ref_dir()` - is one
    /// of its references. Matched structurally, WITHOUT consulting the current
    /// variants, so a ref left behind by a removed or renamed variant is still
    /// recognised as belonging to this test.
    /// Can accept a filename either with or without an extension (eg .png)
    pub fn is_ref_file(&self, filename: &str) -> bool {
        // Test names are snake_case (no `-`), so `-` is always the separator we
        // added between test name and variant/frame - and what stops `foo` from
        // claiming a sibling `foo_bar`'s refs.
        let stem = filename.rsplit_once('.').map_or(filename, |(left, _)| left);
        stem.strip_prefix(&self.name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal definition for matcher tests: only `name` is read by `is_ref_file`.
    fn test_def(name: &str) -> TestDef {
        TestDef {
            name: name.to_owned(),
            group: String::new(),
            kind: Kind::Graph,
            variants: Vec::new(),
            build_node: Box::new(|| unreachable!("not used by is_ref_file")),
        }
    }

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        let load_image = test_def("load_image");
        assert!(load_image.is_ref_file("load_image.png"));

        let resize = test_def("resize");
        assert!(resize.is_ref_file("resize-fit_x.png"));
        assert!(resize.is_ref_file("resize-variant1.png"));
        assert!(resize.is_ref_file("resize-variant2-frame10.png"));
        assert!(resize.is_ref_file("resize-fit_x-frame3.png"));
    }

    #[test]
    fn is_reference_for_test_does_not_claim_a_mismatched_test() {
        let foo = test_def("foo");

        // `foo` must not swallow `foo_bar`'s refs just because it's a name prefix:
        // a sibling's name continues with snake_case chars, never our `-` separator.
        assert!(!foo.is_ref_file("foo_bar.png"));
        assert!(!foo.is_ref_file("foobar.png"));
        assert!(!foo.is_ref_file("foo_bar-fit_x.png"));

        assert!(!foo.is_ref_file("unrelated.png"));
    }
}
