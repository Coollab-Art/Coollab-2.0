//! 3D model tests: each is a folder holding `model.<ext>` plus its assets, its
//! `LICENSE.md` and a `config.json5` framing the camera. `core/` holds the dozen
//! that run in the everyday loop; the `_extras_*` groups hold the rest of the
//! Khronos glTF sample suite, kept out of it by habit with
//! `--ignore-group "_extras*"`. The shared environment maps sit flat at this
//! folder's root.
//!
//! A folder holding several `model.<ext>` files is still one test: the same mesh
//! in several formats, sharing one reference so the importer has to land on the
//! same thing whichever it read (`core/unit_cube`, and `core/unit_cube_material`
//! one rung up for the formats that carry a material).
//!
//! What makes them slow is *not* reading the assets: the former `--benchmark` put
//! `flight_helmet` at 223ms to import 47 MB and 13s to render one 128x96 frame.
//! The cost is inside `render()` and scales with the model's mesh/material count
//! (a pipeline and its shaders per pass), not with the number of pixels - which
//! is why shrinking the render size did not make these cheap.
//!
//! `refs/` holds *our* renders, so they guard against regressions rather than
//! asserting correctness; `--refs-override refs-gltf` compares against the
//! upstream Khronos images instead, at their own resolution. Why that way round,
//! and why these tests declare no render size: `152-Model Reference Sets.md`.

use crate::Result;
use crate::load_variants::load_variants;
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests, sources_from_entries};
use crate::test_kind::Kind;
use compiler::data_graph::{DataGraph, ErasedDataNode};
use compiler::forward_unwired_value_inputs;
use compiler::renderer_3d::DtnScene;
use compiler::renderer_3d::model_parsing::importable_model_extensions;
use std::path::Path;

pub fn tests() -> Result<Vec<TestDef>> {
    discover_tests(&KindLayout {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("src/model_tests"),
        entry_extensions: importable_model_extensions(),
        entry_stem: "model",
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
        kind: Kind::Model,
        sources: sources_from_entries(test.entries, build_scene_graph),
        variants,
    })
}

/// The scene's value pins are inputs of the test's root, so each variant in
/// `config.json5` frames the model by giving its `orbit` / `target`. A model
/// none of whose variants does is framed by its bounding box.
fn build_scene_graph(path: &Path) -> Result<Box<dyn ErasedDataNode>> {
    let mut parent = DataGraph::new();
    let render_size = parent.render_size();

    let mut scene = DtnScene::new(path);
    let has_camera_config = load_variants(&path.with_file_name("config.json5"))?
        .iter()
        .any(|variant| {
            variant.inputs.contains_key("orbit") || variant.inputs.contains_key("target")
        });

    if !has_camera_config
        && let Ok(model) = compiler::renderer_3d::model_parsing::parse_model(path)
        && let Some((min, max)) = model.bounding_box()
    {
        let center = (min + max) * 0.5;
        let size = max - min;
        let radius = size.length() * 1.5;

        // Orbit distance scales with the model size (min 1.0 to avoid clipping on tiny models)
        scene.orbit.metadata = Some(slots::prelude::ValueMetadata::Vector3(
            slots::prelude::Vector3Metadata {
                default: slots::prelude::glam::DVec3::new(radius.max(1.0).into(), 0.0, 90.0),
                ..Default::default()
            },
        ));

        // Point the camera at the bounding box center
        scene.target.metadata = Some(slots::prelude::ValueMetadata::Vector3(
            slots::prelude::Vector3Metadata {
                default: center.into(),
                ..Default::default()
            },
        ));
    }

    scene.render_size.connect(render_size);
    forward_unwired_value_inputs(&mut parent, &mut scene)?;

    let image = parent.add_node(scene);
    parent.set_output(image);

    Ok(Box::new(parent))
}
