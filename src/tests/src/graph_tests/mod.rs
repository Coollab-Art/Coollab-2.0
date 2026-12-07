//! Each test is a Rust function that builds a node - usually a `HirGraph` -
//! via the `compiler::ir` builder API. The runner puts it through
//! `ir::compile` as one compilation unit, so a test's pins and outputs are its
//! signature. Design rationale and rejected alternatives in
//! `80-Runtime Graph Snapshot Tests.md`.
//!
//! A test may expose several such functions instead of one, when the graphs they
//! build must all render the same image - see `graph_tests!`'s braced form and
//! `test_definition::Source`.

/// The text of the shipped rule file at `path`, in `res/Library/Particles`, without its extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

mod _extras_collision_at_scale;
mod _extras_grid_at_scale;
mod _extras_image_read_at_scale;
mod _extras_soak;
mod _extras_sort_at_scale;
mod atomic;
mod compute;
mod conversion;
mod failing;
mod math;
mod particles;
mod renderer_3d;
mod switcher;
mod table;
mod text;
mod value_function;

use crate::Result;
use crate::load_variants::load_variants;
use crate::test_definition::{Check, Source, TestDef, Variant};
use crate::test_kind::Kind;
use compiler::CodeEnvironment;
use compiler::gpu_helpers::HirAllInOneComputePass;
use compiler::hir_graph::*;
use compiler::image::HirLoadImage;
use compiler::ir::*;
use compiler::particles::ParticleShape;
use compiler::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::DtyImageSize;
use slots::prelude::*;
use slots::{Encoding, Form, InputKind, SlotId};
use std::path::{Path, PathBuf};
use utils::user_error;

/// The graph kind's whole public surface: concatenates each submodule's
/// hand-registered `tests()` aggregator (no auto-discovery like ISF), then
/// verifies every `.rs` file on disk is actually registered.
pub fn tests() -> Result<Vec<TestDef>> {
    let mut all = Vec::new();
    all.extend(_extras_collision_at_scale::tests());
    all.extend(_extras_grid_at_scale::tests());
    all.extend(_extras_image_read_at_scale::tests());
    all.extend(_extras_soak::tests());
    all.extend(_extras_sort_at_scale::tests());
    all.extend(atomic::tests());
    all.extend(compute::tests());
    all.extend(conversion::tests());
    all.extend(failing::tests());
    all.extend(math::tests());
    all.extend(particles::tests());
    all.extend(renderer_3d::tests());
    all.extend(switcher::tests());
    all.extend(table::tests());
    all.extend(text::tests());
    all.extend(value_function::tests());
    verify_all_files_registered(&all, "graph_tests")?;
    Ok(all)
}

/// Errors if a `.rs` file under `src/<kind_folder>/` isn't registered as a
/// test - the convention is that every non-`mod.rs` file there is a test
/// built in Rust (a graph test, a Coollab-format test), and an unregistered
/// one (missing from its `graph_tests!` list) never runs.
pub(crate) fn verify_all_files_registered(tests: &[TestDef], kind_folder: &str) -> Result<()> {
    let registered: std::collections::HashSet<&str> =
        tests.iter().map(|test| test.name.as_str()).collect();
    let unregistered: Vec<String> = all_source_file_stems(kind_folder)
        .into_iter()
        .filter(|stem| !registered.contains(stem.as_str()))
        .collect();
    if !unregistered.is_empty() {
        return Err(user_error!(
            "test file(s) on disk under `{kind_folder}` are not registered and will never run: {}.\n  Add each to the `graph_tests!(...)` (or `coollab_tests!(...)`) list in its folder's mod.rs.",
            unregistered.join(", ")
        ));
    }
    Ok(())
}

/// Declare every graph test under a group in one go - or every Coollab-format
/// test, through `coollab_tests!`, the kind told from the module path. Each
/// listed `$module` is a `.rs` file beside the invoking `mod.rs` - or a folder
/// holding a `mod.rs`, once the test needs a second file - expected to expose a
/// builder with the fixed signature `pub fn test() -> Result<Box<dyn
/// ErasedHirNode>>` (`Result<Project>` for a Coollab-format test). Each test's
/// `name`/`group` is derived from the compile-time module path, which is the same
/// either way. A folder-form test's `config.json5` is loaded as its variants
/// (the same layout every other kind uses, see `test_discovery`); variants vary
/// purely by the inputs they give the root, so the graph is built once and
/// reused for all of them.
///
/// A braced list declares several *sources* instead: graphs built differently
/// that must render the same image, checked against one shared reference (see
/// `Source`). Their builders are named `test_<source>` rather than `test`, which
/// keeps every graph-test entry point findable by one pattern, and the source
/// name is that suffix.
///
/// An entry followed by `(check)` is a checked test: its module also exposes
/// `pub fn check(run: &mut CheckRun) -> Result<()>`, which asserts what the
/// graph gives instead of comparing it against a reference (`TestDef::check`).
///
/// ```ignore
/// // atomic/mod.rs
/// graph_tests!(resize_image, load_image { test_load_file, test_embedded_file });
///
/// // particles/mod.rs
/// graph_tests!(pile_settles(check));
///
/// // atomic/resize_image.rs
/// pub fn test() -> Result<Box<dyn ErasedHirNode>> {
///     // build the graph
/// }
///
/// // atomic/load_image/mod.rs
/// pub fn test_load_file() -> Result<Box<dyn ErasedHirNode>> { ... }
/// pub fn test_embedded_file() -> Result<Box<dyn ErasedHirNode>> { ... }
/// ```
#[macro_export]
macro_rules! graph_tests {
    ($($module:ident $({ $($source:ident),* $(,)? })? $(($check:ident))?),* $(,)?) => {
        $(
            // Seen by the other groups, so a soak reuses a test's graph.
            pub(super) mod $module;
        )*
        pub fn tests() -> Vec<$crate::test_definition::TestDef> {
            vec![
                $(
                    $crate::graph_tests::test_def(
                        concat!(module_path!(), "::", stringify!($module)),
                        // Without braces the module exposes the single `test`;
                        // with them, one builder per source.
                        $crate::graph_tests_sources!($module $({ $($source),* })?),
                        $crate::graph_tests_check!($module $(($check))?),
                    ),
                )*
            ]
        }
    };
}

/// The `sources` argument `graph_tests!` builds for one of its entries. Split out
/// because a `macro_rules!` arm cannot expand an optional group inline into two
/// different expressions.
#[doc(hidden)]
#[macro_export]
macro_rules! graph_tests_sources {
    ($module:ident) => {
        vec![$crate::test_definition::Source::only($module::test)]
    };
    ($module:ident { $($source:ident),* }) => {
        vec![
            $(
                $crate::test_definition::Source::named(
                    $crate::graph_tests::source_name(stringify!($source)),
                    $module::$source,
                ),
            )*
        ]
    };
}

/// The `check` argument `graph_tests!` builds for one of its entries: its
/// module's `check` when the entry says `(check)`.
#[doc(hidden)]
#[macro_export]
macro_rules! graph_tests_check {
    ($module:ident) => {
        None
    };
    ($module:ident (check)) => {
        Some($module::check as $crate::test_definition::Check)
    };
}

/// Build the `TestDef` for one graph test, deriving `name` and
/// `group` from `module_path!()` at the call site. For a test in
/// `graph_tests::atomic::load_image`, this gives `name = "load_image"` and
/// `group = "atomic"` - the source layout is the single source of truth for
/// test identity, no per-test duplication. The crate name and the kind module
/// (`graph_tests`, `coollab_tests`, which gives the kind) are dropped, leaving
/// an in-kind group symmetric with ISF's so `--group failing` matches every
/// kind uniformly.
pub fn test_def(module_path: &'static str, sources: Vec<Source>, check: Option<Check>) -> TestDef {
    let mut segments: Vec<&str> = module_path.split("::").collect();
    let name = segments.pop().unwrap_or(module_path).to_owned();
    if !segments.is_empty() {
        segments.remove(0); // drop the crate name (e.g. "tests")
    }
    let kind = match segments.first().copied() {
        Some("coollab_tests") => Kind::Coollab,
        Some("graph_tests") => Kind::Graph,
        other => {
            panic!("a test built in Rust is in `graph_tests` or `coollab_tests`, not {other:?}")
        }
    };
    segments.remove(0); // drop the kind module
    let group = segments.join("/");

    // A test with variants has two files, so it is a folder holding `mod.rs` and
    // `config.json5` - the same shape every other kind uses (`test_discovery`).
    // `load_variants` returns the default single variant if the file is
    // absent; only a malformed file panics.
    let json5_path = config_json5_path(module_path);
    let variants = load_variants(&json5_path)
        .unwrap_or_else(|e| panic!("Failed to load test config '{}': {e}", json5_path.display()));
    if check.is_some() {
        verify_variants_suit_a_check(&variants).unwrap_or_else(|e| {
            panic!("Failed to load test config '{}': {e}", json5_path.display())
        });
    }

    TestDef {
        name,
        group,
        kind,
        sources,
        variants,
        check,
    }
}

/// A checked test compares nothing and chooses its frames itself, so a variant
/// declaring what only a comparison reads is a config error rather than
/// something to ignore.
fn verify_variants_suit_a_check(variants: &[Variant]) -> Result<()> {
    for variant in variants {
        let declared: Vec<&str> = [
            variant.clock.frames.as_ref().map(|_| "clock.frames"),
            variant.ssim.map(|_| "ssim"),
            (!variant.counters.is_empty()).then_some("counters"),
            variant.soak.as_ref().map(|_| "soak"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !declared.is_empty() {
            return Err(user_error!(
                "a variant of a checked test declares {}, which only a compared test reads",
                declared.join(", ")
            )
            .fix("remove them: the check runs the frames it asserts on, and reads what the runtime counted itself (`CheckRun::counted`)"));
        }
    }
    Ok(())
}

/// A source's name, from the `test_`-prefixed builder that produces it. The
/// prefix is what makes every graph-test entry point greppable as one family, so
/// a builder that forgot it is a hard error rather than a source named after the
/// whole function.
pub fn source_name(builder_name: &str) -> &str {
    builder_name.strip_prefix("test_").unwrap_or_else(|| {
        panic!(
            "graph test source builder '{builder_name}' must be named 'test_<source>' - the \
             source is that suffix"
        )
    })
}

/// Path to a test's `config.json5`, derived from its `module_path!()`. File
/// modules under `src/` map 1:1 to the module path, so
/// `tests::graph_tests::atomic::resize_image` is the folder
/// `<crate-root>/src/graph_tests/atomic/resize_image/` (holding `mod.rs`) and its
/// config is `config.json5` inside it. A single-file test has no folder, so the
/// path simply doesn't exist and the default variant applies.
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
/// image through a `source` input name it by relative path in their
/// `config.json5` instead (the runner pins the crate root as the working
/// directory).
pub(crate) fn horizontal_pattern() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test-images/test_pattern_horizontal.png")
}

/// The image of [`horizontal_pattern`], loaded.
pub(crate) fn load_horizontal_pattern(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
    let mut image = HirLoadImage::new();
    image
        .path
        .connect(graph.add_node(HirConstant::new(PathValue::new(horizontal_pattern()))));
    graph.add_node(image)
}

/// Dispatches `pass` once per pixel of an image of `size`.
pub(crate) fn one_invocation_per_pixel(
    graph: &mut HirGraph,
    pass: &mut HirAllInOneComputePass,
    size: OutputPin<DtyImageSize>,
) {
    let size = {
        let mut split = HirSplitImageSize::new();
        split.size.connect(size);
        graph.add_node(split)
    };
    pass.invocation_count_x.connect(size.width);
    pass.set_invocation_count_y(size.height);
}

/// What the particle tests draw each particle as: `shape` of radius 1, filling its sprite,
/// softened inward by its `hardness` input - the look of a particle scene's Sprites by default, a
/// Soft Shape aligned inside of a Particle Shape. A mirror of the shipped Soft Shape kept by hand:
/// a change to it changes these tests only once copied here.
pub(crate) fn soft_shape_sprite(shape: ParticleShape) -> crate::Result<HirValueFunction> {
    let distance = match shape {
        ParticleShape::Disk => "return length(position) - 1.0;",
        ParticleShape::Square => {
            r"let q = abs(position) - vec2f(1.0);
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);"
        }
    };
    let code = format!(
        r"
fn shape_distance(position: vec2f) -> f32 {{
    {distance}
}}

fn main(position: vec2f) -> f32 {{
    let band = 1.0 - hardness() * max(1.0 - footprint(), 0.0);
    return 1.0 - smoothstep(-band, 0.0, shape_distance(position));
}}
"
    );
    let hardness = (
        SlotId::new("hardness")?,
        ValueFunctionType {
            encoding: Encoding::Percentage,
            form: Form::Value,
        },
        InputKind::Ordinary,
    );
    let opacity = ValueFunctionType {
        encoding: Encoding::Opacity,
        form: Form::IMAGE,
    };
    HirValueFunction::new(
        code,
        "main",
        opacity,
        vec![hardness],
        CodeEnvironment::none(),
    )
}

/// [`soft_shape_sprite`] of `shape` added to `graph`, at the hardness a Soft Shape defaults to.
pub(crate) fn add_shape_drawing(
    graph: &mut HirGraph,
    shape: ParticleShape,
) -> crate::Result<OutputPin<TypedAtConstruction>> {
    let mut sprite = soft_shape_sprite(shape)?;
    (sprite.input_pin("hardness")?)
        .connect(graph.add_node(HirConstant::new(SOFT_SHAPE_HARDNESS)))?;
    Ok(graph.add_node(sprite))
}

/// The hardness the shipped Soft Shape defaults to, kept by hand ([`soft_shape_sprite`]).
pub(crate) const SOFT_SHAPE_HARDNESS: PercentageValue = PercentageValue(0.9);

/// Every non-`mod.rs` file stem under `src/<kind_folder>/`. `tests()` compares
/// this against the registered tests to catch a test file that was never added
/// to an `graph_tests!` list.
fn all_source_file_stems(kind_folder: &str) -> Vec<String> {
    let mut stems = Vec::new();
    let mut dirs = vec![
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(kind_folder),
    ];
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
