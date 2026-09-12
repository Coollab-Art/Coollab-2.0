//! A single-file ISF test is `<group>/<name>.fs`; one that also needs a custom
//! vertex shader, a config or an image becomes `<group>/<name>/shader.fs` (+
//! `shader.vs`, `config.json5`, assets). See `test_discovery`.

use crate::Result;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests, sources_from_entries};
use crate::test_kind::Kind;
use compiler::data_graph::ErasedDataNode;
use std::path::{Path, PathBuf};

pub fn tests() -> Result<Vec<TestDef>> {
    discover_tests(&KindLayout {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("src/isf_tests"),
        entry_extensions: vec!["fs".to_owned()],
        entry_stem: "shader",
    })?
    .into_iter()
    .map(test_def)
    .collect()
}

fn test_def(test: DiscoveredTest) -> Result<TestDef> {
    let variants = test.load_variants()?;
    Ok(TestDef {
        name: test.name,
        group: test.group,
        kind: Kind::Isf,
        sources: sources_from_entries(test.entries, build_isf_graph),
        variants,
    })
}

/// Every ISF image input pin is wired to its own `DtnLoadImage` (see
/// `test_image_for` for which picture); every value input pin becomes a
/// blackboard variable, so the config json5's per-variant overrides reach it.
fn build_isf_graph(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    // `ProgressDrive::Variable`: a transition's progress is pinned per variant by
    // its `config.json5`, not swept by a clock.
    let (graph, _role) = compiler::isf::graph_from_file(
        path,
        test_image_for,
        compiler::isf::ProgressDrive::Variable,
        &[],
    )?;
    Ok(Box::new(graph))
}

/// Keyed on the pin name, not the test's group, so that a transition gets two
/// distinguishable images wherever it is filed - see
/// `161-ISF Transition Tests.md`. `drive.mjs` mirrors this mapping.
fn test_image_for(pin_name: &str) -> PathBuf {
    let tests_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    match pin_name {
        "endImage" => tests_root.join("test-images/test_pattern_horizontal.png"),
        _ => tests_root.join("src/isf_tests/isf_test_image.png"),
    }
}
