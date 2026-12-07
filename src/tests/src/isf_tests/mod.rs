//! A single-file ISF test is `<group>/<name>.fs`; one that also needs a custom
//! vertex shader, a config or an image becomes `<group>/<name>/shader.fs` (+
//! `shader.vs`, `config.json5`, assets). See `test_discovery`.

use crate::Result;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests, sources_from_entries};
use crate::test_kind::Kind;
use compiler::hir_graph::{ErasedHirNode, HirGraph};
use compiler::image::HirLoadImage;
use compiler::ir::HirConstant;
use compiler::ir::UpdateRate;
use compiler::{BoundSlots, forward_unwired_value_inputs, plug_unwired_image_inputs_with};
use isf::{IsfLevels, IsfSource};
use scene_format::{FileOnDisk, SceneFormat};
use scene_format::{Scene, SceneHashes, SceneId};
use slots::Interface;
use slots::prelude::PathValue;
use slots::{ArchetypePart, Role};
use std::path::{Path, PathBuf};
use tasks::TaskContext;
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
        check: None,
    })
}

/// The ISF placed as the editor places a scene, a call of its own executable,
/// compiled as the editor compiles it. Every image input pin is wired to its
/// own `HirLoadImage` (see `test_image_for` for which picture); every value
/// input pin is an input of the test's root, which its driver gives: a
/// variant's `inputs` by the input's slot id, its default otherwise.
fn build_isf_graph(path: &Path) -> Result<Box<dyn ErasedHirNode>> {
    let mut parent = HirGraph::new();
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
    let scene = Scene::from_source(
        SceneId::from_raw(0),
        &file_name,
        SceneHashes::of_whole_source(0),
        AsVvisfReadsIt(isf),
    );
    // Labelled after the file.
    let (placed, _) = scene
        .place(isf_stem, &BoundSlots::default(), UpdateRate::EveryFrame)
        .context("Loading failed")?;
    let mut node = placed;

    let interface = scene.interface().ready_or_error()?;
    plug_unwired_image_inputs_with(&mut parent, &mut node, |parent, pin_name| {
        let role = interface
            .input(pin_name)
            .and_then(|input| input.contract.role.as_ref());
        let image = test_image_for(role);
        let mut load = HirLoadImage::new();
        load.label = Some(format!("ISF test image for {pin_name}"));
        load.path
            .connect(parent.add_node(HirConstant::new(PathValue::new(image))));
        parent.add_node(load)
    })?;
    forward_unwired_value_inputs(&mut parent, &mut node)?;
    let output = parent.add_node(node).output_pin()?;
    parent.set_output(output);

    Ok(Box::new(parent))
}

/// The ISF read at level 0 whatever its reads pick: the references are VVISF's, which has no
/// mipmaps.
#[derive(Debug)]
struct AsVvisfReadsIt(IsfSource<FileOnDisk>);

impl SceneFormat for AsVvisfReadsIt {
    fn interface(&self) -> utils::Result<(Interface, Vec<utils::Error>)> {
        self.0.interface_reading_at(IsfLevels::Base)
    }

    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        task: &TaskContext,
    ) -> utils::Result<(HirGraph, Vec<utils::Error>)> {
        (self.0)
            .build_graph_reading_at(IsfLevels::Base, scene_name, bound, task)
            .await
    }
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
