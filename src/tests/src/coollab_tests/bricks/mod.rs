//! Bricks, the WGSL scene files: each placed inlined, its ValueFunction spliced into the shader of
//! what reads it, a shape drawn where a colour is read, baked where stored data is. A function
//! wired where a Brick reads one value is lifted, or read by the domain rule.
//!
//! What the tests of the shipped Bricks (`res/Library/Bricks`) build their projects of is here,
//! beside them: every other file of this folder is a test.

use crate::Result;
use crate::coollab_tests;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, OutputDeclaration, PlacedScene, UiNodeKind};
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{LeafType, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The shipped Brick named `name`.
pub fn shipped(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../apps/editor/res/Library/Bricks")
        .join(format!("{name}.clbbrick"))
}

/// The Brick files `bricks`, each by its id, its name and its path, read as a project copies
/// them.
pub fn scenes(bricks: &[(SceneId, &str, PathBuf)]) -> Result<Scenes> {
    let mut scenes = Scenes::new();
    for (id, name, path) in bricks {
        let source = BrickText::read(path)?;
        scenes.insert_keeping_compiles(Scene::from_source(
            *id,
            *name,
            SceneHashes::of_whole_source(utils::stable_hash(&source.text)),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

/// A UiNode placing the scene `scene`, labelled `label`.
pub fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, UiNodeKind::Scene(PlacedScene::new(scene)))
}

/// The image Output, of colours.
pub fn image_output() -> Result<UiNode> {
    let output = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    };
    Ok(ui_node("image", UiNodeKind::Output(output)))
}

pub fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: label.to_owned(),
        id: NodeId::new(0, utils::stable_hash(label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
pub fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}

coollab_tests!(
    disk_into_isf,
    noise_radius_disk,
    ring_of_diamonds,
    rotated_twice,
    screen_of_two_images,
    sine_of_time_as_radius,
    outlined_disk {
        test_wired,
        test_unwired
    }
);
