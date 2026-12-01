//! Image pixels, built in, placed on the image file beside the test (`pattern.png`, the 64x36
//! test pattern), its `keep_by` set to Brightness on its pin as a dropdown saved it when
//! Brightness was its first option - the label, and the int 0, now Alpha's position - and its
//! `threshold` to 0.5, its pixels drawn by the Sprites built in: the preview of the Sprites UiNode
//! is the pattern's bright pixels as dots - its white border and circle, its yellow, green and
//! bright parts of the hue gradient - and none of its dark grey, nor its red and blue corners,
//! darker than the threshold. A `keep_by` read by its stale int would keep every opaque pixel,
//! and show the whole pattern.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::image::KeepPixelsBy;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BuiltInSource, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, NumberValue, Value};
use slots::{EnumValueBridge, SlotId, SlotPath};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PATTERN: SceneId = SceneId::from_raw(1);
const IMAGE_PIXELS: SceneId = SceneId::from_raw(2);
const SPRITES: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let pattern = ui_node("pattern", UiNodeKind::Scene(PlacedScene::new(PATTERN)));
    let pixels = ui_node("pixels", UiNodeKind::Scene(PlacedScene::new(IMAGE_PIXELS)));
    let sprites = ui_node("sprites", UiNodeKind::Scene(PlacedScene::new(SPRITES)));
    let brightness = EnumValue::from_option(&EnumOption {
        as_int: 0,
        as_string: KeepPixelsBy::Brightness.label().to_owned(),
    });
    let values = vec![
        (pin_key(&pixels, "keep_by")?, Value::Enum(brightness)),
        (
            pin_key(&pixels, "threshold")?,
            Value::Number(NumberValue(0.5)),
        ),
    ];
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![pattern, pixels, sprites],
            connections: vec![
                wire(0, "image", 1, "image")?,
                wire(1, "pixels", 2, "particles")?,
            ],
        },
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// The image beside the test, as a project copies it when imported, Image pixels and Sprites.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/built_in/image_pixels/pattern.png");
    let pattern = SceneCopySource::read(&path)?;
    let built_in = |id: &str| SceneCopySource::BuiltIn(BuiltInSource { id: id.to_owned() });
    let mut scenes = Scenes::new();
    for (id, name, source) in [
        (PATTERN, "pattern", pattern),
        (IMAGE_PIXELS, "Image pixels", built_in("table.image_pixels")),
        (SPRITES, "Sprites", built_in("particles.sprites")),
    ] {
        let hashes = SceneHashes::of_whole_source(source.version_hash());
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            hashes,
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

/// What the value set on the pin `input` of `node`, left unwired, is kept under.
fn pin_key(node: &UiNode, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: ROOT,
        node: node.id,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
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

/// From the output `output` of the UiNode at `from` into the input `input` of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
