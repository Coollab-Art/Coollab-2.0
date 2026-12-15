//! A PNG - its encoding known only once decoded - mixed by the shipped Mix Colors a quarter of the
//! way toward a transparent colour, in Oklab, its default space, into an image Output: the test
//! pattern, as bright as the file, a quarter transparent. The file is sampled as it is decoded,
//! then converted into the space chosen by flags computed from its encoding at runtime, never
//! through an encoding the compiler picks.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{copied_scene, image_output_node, shipped_brick, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, PlacedScene, StoredKind, ValueDeclaration, own_ui_node_value_key,
};
use runtime::AuthoredId;
use runtime::ValueKey;
use scene_format::{SceneId, Scenes};
use slots::prelude::{ColorValue, PercentageValue, Value};
use slots::{EditingSpec, LeafType, SlotId, SlotPath, SlotType, ValueType};

const ROOT: SceneId = SceneId::from_raw(0);
const MIX: SceneId = SceneId::from_raw(1);
const PATTERN: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let transparent = ui_node(
        "transparent",
        StoredKind::Value(ValueDeclaration {
            label: "color".to_owned(),
            slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
            editing_spec: EditingSpec::default(),
        }),
    );
    let mix = ui_node("mix", StoredKind::Scene(PlacedScene::new(MIX)));
    let pattern = ui_node("pattern", StoredKind::Scene(PlacedScene::new(PATTERN)));
    let values = vec![
        (
            own_ui_node_value_key(ROOT, transparent.id()),
            Value::Color(ColorValue::TRANSPARENT),
        ),
        (
            ValueKey::AuthoredValue {
                scene: ROOT,
                of: AuthoredId::from(mix.id()),
                slot: SlotPath::of_slot(SlotId::new("t")?),
            },
            Value::Percentage(PercentageValue(0.25)),
        ),
    ];
    let graph = UiGraph::new(
        ROOT,
        vec![pattern, transparent, mix, image_output_node()?],
        vec![
            wire(0, "image", 2, "a")?,
            wire(1, GRAPH_UI_NODE_PIN, 2, "b")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes()?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// The shipped Mix Colors, and the test pattern as a project copies it from the library.
fn scenes() -> Result<Scenes> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(MIX, "Mix Colors")?);
    scenes.insert_keeping_compiles(copied_scene(PATTERN, "test-images/test_pattern_small.png")?);
    Ok(scenes)
}
