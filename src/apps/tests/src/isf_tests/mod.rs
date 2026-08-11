//! A single-file ISF test is `<group>/<name>.fs`; one that also needs a custom
//! vertex shader, a sidecar or an image becomes `<group>/<name>/shader.fs` (+
//! `shader.vs`, `config.json5`, assets). See `test_discovery`.

use crate::Result;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests};
use crate::test_kind::Kind;
use compiler::data_graph::{DataGraph, ErasedDataNode};
use compiler::image::DtnLoadImage;
use compiler::ir::DtnConstant;
use compiler::isf::DtnIsf;
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use std::path::Path;
use values::prelude::PathValue;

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
    let test_cases = test.load_test_cases()?;
    let path = test.entry;
    Ok(TestDef {
        file: test.name,
        folder: test.folder,
        kind: Kind::Isf,
        test_cases,
        build_node: Box::new(move || build_isf_graph(&path)),
    })
}

/// Every ISF image input pin is wired to a single shared `DtnLoadImage`
/// node feeding the same default test image
/// (matches the official ISF preview website).
/// Every value input pin becomes a blackboard variable, so the sidecar
/// json5's per-case overrides apply to it through the Blackboard.
fn build_isf_graph(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    let mut parent = DataGraph::new();
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "ISF file should have a valid UTF-8 stem".to_owned())?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));

    let isf_content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read ISF file: {e}"))?;

    let mut node = DtnIsf::new(isf_folder, &isf_content, &format!("{isf_stem}.fs"))
        .map_err(|e| format!("Compilation failed: {e}"))?;

    plug_unwired_image_inputs_with(&mut parent, &mut node, |parent| {
        let test_image_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/isf_tests/isf_test_image.png");
        let mut load = DtnLoadImage::new();
        load.label = Some("ISF test image".to_owned());
        load.path
            .connect(parent.add_node(DtnConstant::new(PathValue::new(test_image_path))));
        parent.add_node(load)
    })?;
    plug_unwired_value_inputs_with_variables(&mut parent, &mut node)?;
    let output = parent.add_node(node);
    parent.set_output(output);

    Ok(Box::new(parent))
}
