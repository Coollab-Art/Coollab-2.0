//! Defines a test to run

use crate::Result;
use crate::run_tests::CheckRun;
use crate::test_inputs::read_image_size;
use crate::test_kind::Kind;
use compiler::hir_graph::ErasedHirNode;
use runtime::{AuthoredTables, Clock, Counter, ValueKey};
use serde::Deserialize;
use slots::InheritedRole;
use slots::prelude::{TimePointValue, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
use utils::{ImageSize, ResultExt, number_of_digits, user_error};

/// What a test's graph produces, and so what its reference file is. Not declared
/// by the test: it is read off the root HirNode's output pin before compiling
/// anything, so the graph is the single source of truth. See
/// `159-Text Snapshot Tests.md`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestOutput {
    /// An image, compared against a `.png` by SSIM.
    Image,
    /// A string the graph formatted itself, compared against a `.txt` exactly.
    Text,
    /// A Table, or one column of one, written as a CSV, each cell as a
    /// table authored in an app holds it, and compared against a `.csv`
    /// exactly: what a scene of the table operations gives, which no graph
    /// can format into a string, and which is read best as a table.
    Table,
}

impl TestOutput {
    pub fn extension(self) -> &'static str {
        match self {
            TestOutput::Image => "png",
            TestOutput::Text => "txt",
            TestOutput::Table => "csv",
        }
    }

    /// Every extension a reference file can have, for the bookkeeping that has
    /// to accept any (see `reference_files`).
    pub fn every_extension() -> [&'static str; 3] {
        [
            TestOutput::Image.extension(),
            TestOutput::Text.extension(),
            TestOutput::Table.extension(),
        ]
    }
}

pub struct TestDef {
    /// The test's name, what `--test` / `--ignore-test` match.
    /// This is NOT the name to use for the output reference image. Use ref_file_path() instead.
    pub name: String,
    /// The group the test lives in, for `--group` / `--ignore-group`. Always a
    /// single path segment: tests are exactly `<kind>_tests/<group>/<test>` deep.
    pub group: String,
    /// Test kind for the `--kind` filter.
    pub kind: Kind,
    /// Ways of producing this test's image, all of which must produce the *same*
    /// one - see `Source`. Most tests have exactly one.
    pub sources: Vec<Source>,
    /// How the test is judged, with the variants it is judged on, read from
    /// its `config.json5`: `Err` for a config that does not read, which fails
    /// this test alone.
    pub judgement: Result<Judgement>,
}

/// How a test is judged, and its variants. A variant's inputs are its root's
/// arguments, not a rebuilt graph - so each source is compiled once and its
/// executable reused for every variant.
///
/// Every input a variant names must exist in *every* source, which
/// `TestArguments::resolve` enforces by erroring on an unknown name: a source
/// ignoring one would render two variants identically while they are
/// compared against two different references. So that strictness is what
/// makes a multi-source test coherent, not just a typo catcher
/// (`158-Test Sources.md`).
pub enum Judgement {
    /// What its graph outputs on the frames each variant names, compared
    /// against a reference.
    Compared(Vec<ComparedVariant>),
    /// What its check asserts on what its graph gives, run on every source
    /// and variant. The check drives the frames itself (`src/tests/README.md`,
    /// "Checked tests"), so a variant names none.
    Checked {
        check: Check,
        variants: Vec<Variant>,
    },
}

/// A checked test's assertions, `Err` for a failed one (`verify!`).
pub type Check = fn(&mut CheckRun) -> Result<()>;

/// One way of producing a test's image. A test with several sources renders each
/// of them against the *same* reference - that is how "these must look identical"
/// is asserted: the same model exported to several formats, or the same picture
/// reached through `HirLoadFile` and through `HirEmbeddedFile`.
///
/// The sharing is structural: a source cannot declare a reference of its own. One
/// that legitimately cannot match is not a source of that test - it belongs to a
/// sibling test whose subject is narrowed to what it *can* express (a cube with no
/// material, no normals, ...), so the format keeps its coverage instead of being
/// dropped or given a looser tolerance. Why an axis rather than a declared
/// reference alias, and why no escape hatch: `158-Test Sources.md`.
pub struct Source {
    /// Distinguishes this source in the output lines and `tmp/` file names - never
    /// in a reference's, which is the whole point. `None` for the single source of
    /// a test that has only one, so those read exactly as they did before sources
    /// existed.
    pub name: Option<String>,
    /// The test's root, built exactly once - hence `FnOnce`, which is what
    /// makes the runner take its `TestDef`s by value (`158-Test Sources.md`).
    pub build_root: Box<dyn FnOnce() -> Result<Root>>,
}

impl Source {
    /// The only source of a test, so it needs no name to be told apart.
    pub fn only<R: IntoRoot>(build: impl FnOnce() -> Result<R> + 'static) -> Self {
        Self {
            name: None,
            build_root: Box::new(move || build()?.into_root()),
        }
    }

    pub fn named<R: IntoRoot>(
        name: impl Into<String>,
        build: impl FnOnce() -> Result<R> + 'static,
    ) -> Self {
        Self {
            name: Some(name.into()),
            build_root: Box::new(move || build()?.into_root()),
        }
    }
}

/// What a test's builder returns, made into its root: a graph test's HirNode,
/// a Coollab-format test's project (`coollab_tests::Project`).
pub trait IntoRoot {
    fn into_root(self) -> Result<Root>;
}

/// What a source builds: the test's root HirNode, whose signature is the
/// test's signature - the runner compiles it as one compilation unit,
/// exactly like a gated container body - and what the app writes into each
/// simulation of it.
pub struct Root {
    pub node: Box<dyn ErasedHirNode>,
    pub authored: Authored,
}

/// What an app writes into a simulation it instantiates, as the editor
/// does from its document: the values set on the inputs no wire feeds
/// (a placed scene's pins, a Value UiNode's value, an Input UiNode's
/// default), and the cells of the tables authored in it. Written before
/// the first frame, which applies them.
#[derive(Clone, Default)]
pub struct Authored {
    pub values: Vec<(ValueKey, Value)>,
    pub tables: AuthoredTables,
}

/// A root taking all it reads as its inputs, as a graph test's does.
impl IntoRoot for Box<dyn ErasedHirNode> {
    fn into_root(self) -> Result<Root> {
        Ok(Root {
            node: self,
            authored: Authored::default(),
        })
    }
}

/// What every variant gives, compared or checked - all a checked test's
/// variant is, so its `config.json5` refuses by name a key only a compared
/// test reads (`clock.frames`, `ssim`, `counters`, `soak`).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// Goes into the reference image filename (`{test_name}-{variant_name}.png`
    /// when present; falls back to `{test_name}-variant{idx}.png` otherwise).
    #[serde(default)]
    pub name: Option<String>,
    /// What the test's driver gives its root instead of what it would, by
    /// slot id: the root's own inputs (an ISF's), and the inherited roles it
    /// reads - `render_size` (`[width, height]`, read through
    /// `render_size()`), `current_date`, even `current_time`, which then holds
    /// on every frame. See `TestArguments::resolve`.
    #[serde(default)]
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// How the driver runs time.
    #[serde(default)]
    pub clock: TestClock,
}

/// A compared test's variant: what every variant gives, and the frames it
/// compares and how.
#[derive(Deserialize, Debug, Clone)]
#[serde(from = "ComparedVariantConfig")]
pub struct ComparedVariant {
    pub variant: Variant,
    /// The frames compared, each against a reference of its own, the ones
    /// before run too, unseen: frame 0 alone unless the variant gives some.
    pub frames: Vec<u32>,
    /// Minimum SSIM this variant must reach to pass. `None` falls back to
    /// `DEFAULT_SSIM`. Loosen it for a variant whose render legitimately drifts
    /// across platforms in a way SSIM over-penalizes while the visual difference is still imperceptible (e.g. gaussian blur).
    pub ssim: Option<f64>,
    /// What the runtime must count while it makes a frame, by frame: the
    /// contract of an optimization (`guidelines/testing.md`). A variant
    /// declaring any, or a soak, runs on an empty cache store, so what it
    /// measures never depends on the tests before it.
    pub counters: BTreeMap<u32, BTreeMap<Counter, u64>>,
    /// Makes the frames before each of `frames` a soak (`run_tests/soak.rs`).
    pub soak: Option<Soak>,
}

impl Default for ComparedVariant {
    fn default() -> Self {
        ComparedVariantConfig::default().into()
    }
}

/// A compared variant as its `config.json5` spells it: its frames in its
/// `clock`.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ComparedVariantConfig {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    inputs: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    clock: ComparedClockConfig,
    #[serde(default)]
    ssim: Option<f64>,
    #[serde(default)]
    counters: BTreeMap<u32, BTreeMap<Counter, u64>>,
    #[serde(default)]
    soak: Option<Soak>,
}

/// A compared variant's `clock`: a [`TestClock`], and the frames it compares.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ComparedClockConfig {
    #[serde(default)]
    start_time: f64,
    #[serde(default)]
    timestep: Option<f64>,
    #[serde(default)]
    frames: Option<Vec<u32>>,
}

impl From<ComparedVariantConfig> for ComparedVariant {
    fn from(config: ComparedVariantConfig) -> Self {
        let ComparedVariantConfig {
            name,
            inputs,
            clock:
                ComparedClockConfig {
                    start_time,
                    timestep,
                    frames,
                },
            ssim,
            counters,
            soak,
        } = config;
        Self {
            variant: Variant {
                name,
                inputs,
                clock: TestClock {
                    start_time,
                    timestep,
                },
            },
            frames: frames.unwrap_or_else(|| vec![0]),
            ssim,
            counters,
            soak,
        }
    }
}

/// What changes during a soak, cycle after cycle.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Soak {
    /// A cycle's length, in frames.
    pub every: u32,
    /// The inputs each cycle gives, in turn, over the variant's own: no
    /// render size, which `sizes` cycles.
    #[serde(default)]
    pub inputs: Vec<BTreeMap<String, serde_json::Value>>,
    /// The render sizes of an image test's cycles, in turn.
    #[serde(default)]
    pub sizes: Vec<ImageSize>,
    /// Whether each cycle restarts the simulation, its states reset.
    #[serde(default)]
    pub restart: bool,
}

/// How a test's driver runs time: from `start_time`, `timestep` a frame,
/// whatever the frame took to make, so every machine renders the same
/// frames. Not an input of the root: `current_time`, `frame_delta`,
/// `frame_index` and `frame_rate` all follow from it, consistently.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct TestClock {
    /// The time of frame 0, in seconds.
    #[serde(default)]
    pub start_time: f64,
    /// How far each frame moves time, in seconds: 1/60 s unless given.
    #[serde(default)]
    pub timestep: Option<f64>,
}

/// The timestep of a test's clock unless its variant gives one: 1/60 s,
/// rounded to the nearest nanosecond.
const DEFAULT_TIMESTEP: Duration = Duration::from_nanos(16_666_667);
const DEFAULT_FRAME_RATE_IN_HERTZ: f64 = 60.0;

impl TestClock {
    /// The clock of frame `frame`: `start_time`, plus `frame` timesteps.
    pub fn of_frame(&self, frame: u32) -> utils::Result<Clock> {
        let (timestep, frame_rate_in_hertz) = match self.timestep {
            None => (DEFAULT_TIMESTEP, DEFAULT_FRAME_RATE_IN_HERTZ),
            Some(seconds) => (
                Duration::try_from_secs_f64(seconds)
                    .ok()
                    .filter(|timestep| !timestep.is_zero())
                    .ok_or_else(|| {
                        user_error!("a clock's timestep of {seconds} s is no duration")
                            .fix("give it a positive number of seconds")
                    })?,
                1.0 / seconds,
            ),
        };
        Ok(Clock::of_fixed_step(
            TimePointValue::from_seconds_f64(self.start_time).0,
            u64::from(frame),
            timestep,
            frame_rate_in_hertz,
        ))
    }
}

impl Variant {
    /// The size its root renders at when it reads the render size: its
    /// `inputs.render_size`. 128x96 is right for almost every test, so
    /// declaring one is the exception - see `guidelines/testing.md`.
    pub fn render_size(&self) -> utils::Result<ImageSize> {
        match self
            .inputs
            .get(InheritedRole::render_size().slot_id().as_str())
        {
            Some(size) => read_image_size(size).context("reading the variant's render size"),
            None => ImageSize::new(128, 96),
        }
    }
}

/// A variant of either judgement, as its test names it: what every variant
/// gives, and the frames a compared one compares, which the names of its
/// frames are padded to.
pub trait NamedVariant {
    fn variant(&self) -> &Variant;
    /// `None` for a checked test's, whose frames its check chooses.
    fn compared_frames(&self) -> Option<&[u32]>;
}

impl NamedVariant for Variant {
    fn variant(&self) -> &Variant {
        self
    }

    fn compared_frames(&self) -> Option<&[u32]> {
        None
    }
}

impl NamedVariant for ComparedVariant {
    fn variant(&self) -> &Variant {
        &self.variant
    }

    fn compared_frames(&self) -> Option<&[u32]> {
        Some(&self.frames)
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
    pub fn label(&self, source: Option<&str>) -> String {
        self.path_name(&self.with_source(source))
    }

    /// The one spelling of the path-name rule: `<kind>/<group>/<stem>`.
    fn path_name(&self, stem: &str) -> String {
        format!("{}/{stem}", self.group_path())
    }

    /// `<kind>/<group>`: the group, told apart from another kind's group of
    /// the same name.
    pub fn group_path(&self) -> String {
        format!("{}/{}", self.kind, self.group)
    }

    /// Flat name for this test's files in `tmp/`: `<kind>-<group>-<test>`. tmp is
    /// deliberately flat for easy browsing, so the kind and group ride in the
    /// name - up front, mirroring the output lines and sorting the directory by
    /// kind and group.
    pub fn tmp_label(&self, source: Option<&str>) -> String {
        self.flat_name(&self.with_source(source))
    }

    /// `<test>[-<source>]` - the whole test, or one source of it.
    fn with_source(&self, source: Option<&str>) -> String {
        match source {
            Some(source) => format!("{}-{source}", self.name),
            None => self.name.clone(),
        }
    }

    /// The one spelling of the flat-name rule: `<kind>-<group>-<stem>`.
    fn flat_name(&self, stem: &str) -> String {
        format!("{}-{}-{stem}", self.kind, self.group)
    }

    /// `<test>[-<source>][-<variant>][-frame<n>]` - identifies one rendered frame
    /// *within* this test, the variant `variant_index` of `variants`. Anything
    /// living in the flat `tmp/` prepends `<kind>-<group>-` via `tmp_file_stem`,
    /// and output lines prepend `<kind>/<group>/` via `display_name`.
    fn file_stem(
        &self,
        variants: &[impl NamedVariant],
        source: Option<&str>,
        variant_index: usize,
        frame: Option<u32>,
    ) -> String {
        let variant = &variants[variant_index];

        let mut res = self.with_source(source);
        match &variant.variant().name {
            Some(name) => res.push_str(&format!("-{name}")),
            None => {
                if variants.len() > 1 {
                    res.push_str(&format!("-variant{variant_index}"));
                }
            }
        }
        if let Some(frame) = frame
            && let Some(frames) = variant.compared_frames()
            && frames != [0]
        {
            // Left-pad so all the refs of a given variant have the same number of digits and properly sort alphabetically
            let digits = number_of_digits(frames.iter().max().copied().unwrap_or(0));
            res.push_str(&format!("-frame{frame:0digits$}"));
        }
        res
    }

    /// `<test>[-<variant>][-frame<n>]` - the reference's file name inside
    /// `ref_dir()` (which carries the kind and group), extension aside.
    /// Deliberately *without* the source: every source of a test is compared
    /// against the same reference, which is what makes them assert their
    /// equivalence.
    ///
    /// The stem, not the file name, is what reference bookkeeping matches on -
    /// see `TestOutput::every_extension`.
    pub fn ref_file_stem(
        &self,
        variants: &[ComparedVariant],
        variant_index: usize,
        frame: u32,
    ) -> String {
        self.file_stem(variants, None, variant_index, Some(frame))
    }

    /// Where this test's references live, relative to the refs root:
    /// `<kind>/<group>` - mirroring where the test itself lives
    /// (`src/<kind>_tests/<group>/`).
    pub fn ref_dir(&self) -> PathBuf {
        PathBuf::from(self.kind.to_string()).join(&self.group)
    }

    /// The reference's path relative to the refs root, extension aside:
    /// `<kind>/<group>/<stem>`.
    pub fn ref_file_path_stem(
        &self,
        variants: &[ComparedVariant],
        variant_index: usize,
        frame: u32,
    ) -> PathBuf {
        self.ref_dir()
            .join(self.ref_file_stem(variants, variant_index, frame))
    }

    /// The reference's path relative to the refs root:
    /// `<kind>/<group>/<stem>.<png|txt|csv>`.
    pub fn ref_file_path(
        &self,
        variants: &[ComparedVariant],
        variant_index: usize,
        frame: u32,
        output: TestOutput,
    ) -> PathBuf {
        self.ref_dir().join(format!(
            "{}.{}",
            self.ref_file_stem(variants, variant_index, frame),
            output.extension()
        ))
    }

    /// What output lines print for one frame, or a whole variant when `frame`
    /// is `None`: `<kind>/<group>/<stem>`. For a single-source test that is
    /// its reference's path minus the `.png`; a multi-source one names the
    /// source too, so a failure says which of them disagreed with the shared
    /// reference.
    pub fn display_name(
        &self,
        variants: &[impl NamedVariant],
        source: Option<&str>,
        variant_index: usize,
        frame: Option<u32>,
    ) -> String {
        self.path_name(&self.file_stem(variants, source, variant_index, frame))
    }

    /// Flat name for one frame's files in `tmp/` (see `tmp_label`):
    /// `<kind>-<group>-<stem>`.
    pub fn tmp_file_stem(
        &self,
        variants: &[impl NamedVariant],
        source: Option<&str>,
        variant_index: usize,
        frame: Option<u32>,
    ) -> String {
        self.flat_name(&self.file_stem(variants, source, variant_index, frame))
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
            sources: Vec::new(),
            judgement: Ok(Judgement::Compared(Vec::new())),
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

    #[test]
    fn every_source_of_a_test_shares_one_reference() {
        let mut test = test_def("cube");
        test.group = "core".to_owned();
        test.kind = Kind::Model;
        let variants = [ComparedVariant::default()];

        // The source names the output line so a failure says which format broke...
        assert_eq!(
            test.display_name(&variants, Some("obj"), 0, Some(0)),
            "model/core/cube-obj"
        );
        assert_eq!(
            test.display_name(&variants, Some("gltf"), 0, Some(0)),
            "model/core/cube-gltf"
        );
        // ...while they all render against the very same reference.
        assert_eq!(
            test.ref_file_path(&variants, 0, 0, TestOutput::Image),
            PathBuf::from("model").join("core").join("cube.png")
        );
    }

    #[test]
    fn a_text_test_snapshots_a_txt_beside_where_its_png_would_be() {
        let mut test = test_def("math_expression");
        test.group = "math".to_owned();
        let variants = [ComparedVariant::default()];

        assert_eq!(
            test.ref_file_path(&variants, 0, 0, TestOutput::Text),
            PathBuf::from("graph")
                .join("math")
                .join("math_expression.txt")
        );
        // Which is why bookkeeping matches the stem: the two paths differ only there.
        assert_eq!(
            test.ref_file_path_stem(&variants, 0, 0),
            PathBuf::from("graph").join("math").join("math_expression")
        );
    }

    #[test]
    fn a_single_source_test_names_its_frames_exactly_as_its_reference() {
        let mut test = test_def("load_image");
        test.group = "atomic".to_owned();
        let variants = [ComparedVariant::default()];

        assert_eq!(
            test.display_name(&variants, None, 0, Some(0)),
            "graph/atomic/load_image"
        );
        assert_eq!(
            test.tmp_file_stem(&variants, None, 0, Some(0)),
            "graph-atomic-load_image"
        );
    }

    #[test]
    fn a_compared_variant_reads_its_frames_from_its_clock() {
        let variant: ComparedVariant =
            json5::from_str("{ clock: { start_time: 2.5, frames: [3, 10] }, ssim: 0.9 }").unwrap();
        assert_eq!(variant.frames, [3, 10]);
        assert_eq!(variant.variant.clock.start_time, 2.5);
        // Frame 0 alone unless it names some.
        let unnamed: ComparedVariant = json5::from_str("{}").unwrap();
        assert_eq!(unnamed.frames, [0]);
    }

    #[test]
    fn a_checked_variant_refuses_what_only_a_compared_one_reads() {
        assert!(json5::from_str::<Variant>("{ name: \"big\", inputs: { speed: 2 } }").is_ok());
        for compare_only in [
            "{ clock: { frames: [10] } }",
            "{ ssim: 0.9 }",
            "{ counters: { \"5\": { OpsExecuted: 0 } } }",
            "{ soak: { every: 10 } }",
        ] {
            assert!(
                json5::from_str::<Variant>(compare_only).is_err(),
                "{compare_only}"
            );
        }
        // The same keys are a compared variant's.
        assert!(
            json5::from_str::<ComparedVariant>("{ clock: { frames: [10] }, ssim: 0.9 }").is_ok()
        );
    }
}
