//! A single-file ISF test is `<group>/<name>.fs`; one that also needs a custom
//! vertex shader, a config or an image becomes `<group>/<name>/shader.fs` (+
//! `shader.vs`, `config.json5`, assets). See `test_discovery`.

use crate::Result;
use crate::apply_variable_overrides::test_value_key;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests, sources_from_entries};
use crate::test_kind::Kind;
use compiler::data_graph::{DataGraph, ErasedDataNode};
use compiler::image::DtnLoadImage;
use compiler::ir::DtnConstant;
use compiler::{
    BoundSlots, plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_stored_reads,
};
use isf::IsfSource;
use runtime::operations::UpdateRate;
use scene_format::{CallableScene, SceneId};
use slots::prelude::PathValue;
use slots::{ArchetypePart, Role};
use std::path::{Path, PathBuf};
use utils::{OptionExt, ResultExt};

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

/// The ISF placed as the editor places a scene, a call of its own module,
/// compiled as the editor compiles it. Every image input pin is wired to its
/// own `DtnLoadImage` (see `test_image_for` for which picture); every value
/// input pin reads an entry of the simulation's value store, so the config
/// json5's per-variant overrides reach it.
fn build_isf_graph(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    let mut parent = DataGraph::new();
    let isf_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("ISF file should have a valid UTF-8 stem")?;
    let isf_folder = path.parent().unwrap_or(Path::new("."));

    let fragment = std::fs::read_to_string(path).context("Failed to read ISF file")?;

    // A version the reference may run differently is the test's to show,
    // not a reason not to render it.
    let file_name = format!("{isf_stem}.fs");
    let isf = IsfSource::read_beside(isf_folder, &file_name, &fragment)?;
    // The only scene of the test: any id does.
    let scene = CallableScene::from_source(SceneId::from_raw(0), &file_name, 0, isf);
    // Labelled after the file.
    let (mut node, _) = scene
        .place(isf_stem, &BoundSlots::default(), UpdateRate::EveryFrame)
        .context("Loading failed")?;

    let interface = scene.interface()?;
    plug_unwired_image_inputs_with(&mut parent, &mut node, |parent, pin_name| {
        let role = interface
            .input(pin_name)
            .and_then(|input| input.contract.role.as_ref());
        let image = test_image_for(role);
        let mut load = DtnLoadImage::new();
        load.label = Some(format!("ISF test image for {pin_name}"));
        load.path
            .connect(parent.add_node(DtnConstant::new(PathValue::new(image))));
        parent.add_node(load)
    })?;
    plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, test_value_key)?;
    let output = parent.add_node(node).output_pin()?;
    parent.set_output(output);

    Ok(Box::new(parent))
}

/// Keyed on the input's role, not the test's group, so that a transition gets
/// two distinguishable images wherever it is filed - see
/// `161-ISF Transition Tests.md`. `drive.mjs` mirrors this mapping.
fn test_image_for(role: Option<&Role>) -> PathBuf {
    let tests_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    match role {
        Some(Role::Archetype(ArchetypePart::TransitionTo)) => {
            tests_root.join("test-images/test_pattern_horizontal.png")
        }
        _ => tests_root.join("src/isf_tests/isf_test_image.png"),
    }
}
