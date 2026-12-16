//! A Switcher of two layers, both showing their first column: white and blue squares at the
//! bottom, an orange disk on top, each blending through the shipped Normal Blend, the top one at
//! an opacity of a half. The disk shows half see-through over the squares, which show as they
//! are around it.

use crate::Result;
use crate::coollab_tests::{
    Project, copied_scene, image_output_node, shipped_brick, ui_node, wire,
};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    Clip, CompileTimeValues, GRAPH_UI_NODE_PIN, GridCell, GridColumn, GridColumnId, Layer, LayerId,
    NestedUiPlacement, Placement, SELECTION_INPUT, StoredKind, Switcher, SwitcherScene,
    SwitcherSettings, blend_input, selection_options,
};
use runtime::ValueKey;
use runtime::operations::prelude::WhileHidden;
use scene_format::{Placed, PlacedAs, Scene, SceneHashes, SceneId, ScenePlacementId, Scenes};
use slots::prelude::{EnumValue, PercentageValue, Value};
use slots::{SlotId, SlotPath};
use std::collections::BTreeMap;

const ROOT: SceneId = SceneId::from_raw(0);
const SWITCHER: SceneId = SceneId::from_raw(1);
const SQUARES: SceneId = SceneId::from_raw(2);
const DISK: SceneId = SceneId::from_raw(3);
const NORMAL_BLEND: SceneId = SceneId::from_raw(4);

const FOLDER: &str = "src/coollab_tests/switcher/two_layers_at_a_blends_opacity";

pub fn test() -> Result<Project> {
    let bottom = LayerId::new(1, 0);
    let top = LayerId::new(1, 1);
    let top_blend = ScenePlacementId::new(2, 1);
    let layer = |id: LayerId, order: f64, blend: ScenePlacementId| -> Result<Layer> {
        let nested = NestedUiPlacement {
            output: SlotId::new("main")?,
            placement: placement(blend, NORMAL_BLEND, "Normal Blend"),
        };
        Ok(Layer {
            id,
            name: format!("layer {order}"),
            order,
            nested: BTreeMap::from([(blend_input(), nested)]),
        })
    };
    let column = GridColumnId::new(4, 0);
    let columns = vec![GridColumn {
        id: column,
        name: None,
    }];
    let first_column = Value::Enum(EnumValue::from_option(&selection_options(&columns)[1]));
    let switcher = Switcher {
        scene: SWITCHER,
        settings: SwitcherSettings {
            columns,
            while_hidden: WhileHidden::Resume,
        },
        layers: vec![
            layer(bottom, 0.0, ScenePlacementId::new(2, 0))?,
            layer(top, 1.0, top_blend)?,
        ],
        clips: vec![
            Clip {
                cell: GridCell {
                    layer: bottom,
                    column,
                },
                placement: placement(ScenePlacementId::new(3, 0), SQUARES, "squares"),
                while_hidden: None,
            },
            Clip {
                cell: GridCell { layer: top, column },
                placement: placement(ScenePlacementId::new(3, 1), DISK, "disk"),
                while_hidden: None,
            },
        ],
    };
    let values = vec![
        (
            value_of(bottom.as_authored(), SELECTION_INPUT)?,
            first_column.clone(),
        ),
        (value_of(top.as_authored(), SELECTION_INPUT)?, first_column),
        (
            value_of(top_blend.as_authored(), "opacity")?,
            Value::Percentage(PercentageValue(0.5)),
        ),
    ];
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node("switcher", StoredKind::placing_scene(SWITCHER)),
            image_output_node()?,
        ],
        vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes(switcher)?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// A placement `id` of the scene `scene`, labelled `label`, nothing set on it.
fn placement(id: ScenePlacementId, scene: SceneId, label: &str) -> Placement {
    Placement::new(
        id,
        label,
        Placed::Scene(scene, PlacedAs::Scene),
        CompileTimeValues::new(),
    )
}

/// What the value of the input `input` of `of`, held by the Switcher, is kept under.
fn value_of(of: runtime::AuthoredId, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::AuthoredValue {
        scene: SWITCHER,
        of,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

/// The scenes the Switcher places, and the Switcher, made against them.
fn scenes(switcher: Switcher) -> Result<Scenes> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(
        SQUARES,
        &format!("{FOLDER}/checkerboard.clbbrick"),
    )?);
    scenes.insert_keeping_compiles(copied_scene(DISK, &format!("{FOLDER}/disk.clbbrick"))?);
    scenes.insert_keeping_compiles(shipped_brick(NORMAL_BLEND, "Normal Blend")?);
    let switcher = SwitcherScene::new(switcher, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        SWITCHER,
        "switcher",
        SceneHashes::of_whole_source(0),
        switcher,
    ));
    Ok(scenes)
}
