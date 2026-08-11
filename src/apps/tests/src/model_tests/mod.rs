//! 3D model tests: each is a folder holding `model.<ext>` plus its assets, its
//! `LICENSE.md` and a `config.json5` framing the camera. `core/` holds the dozen
//! that run in the everyday loop; the `_extras_*` groups hold the rest of the
//! Khronos glTF sample suite, kept out of it by habit with
//! `--ignore-folder "_extras*"`. The shared environment maps sit flat at this
//! folder's root.
//!
//! What makes them slow is *not* reading the assets: `--benchmark` puts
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
use crate::test_definition::TestDef;
use crate::test_discovery::{DiscoveredTest, KindLayout, discover_tests};
use crate::test_kind::Kind;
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
    let test_cases = test.load_test_cases()?;
    let path = test.entry;
    Ok(TestDef {
        file: test.name,
        folder: test.folder,
        kind: Kind::Model,
        test_cases,
        build_node: Box::new(move || {
            compiler::renderer_3d::compile_scene(&path).map_err(Into::into)
        }),
    })
}
