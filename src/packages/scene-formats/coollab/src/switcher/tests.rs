use super::*;
use crate::ui_graph::{NodeId, UiConnection, UiGraph, UiNode, UiNodeIndex, build_preview_graph};
use crate::{BrickText, CompileTimeValues, GRAPH_UI_NODE_PIN, OutputDeclaration, StoredKind};
use compiler::{CompileDebugOptions, SharedModuleResolver, compile_root};
use runtime::operations::Executable;
use runtime::operations::prelude::{OpSwitcher, Operation};
use scene_format::{Placed, PlacedAs, Scene, SceneHashes, ScenePlacementId};
use shader_utils::NAGA_STACK_SIZE;
use slots::SlotType;
use tasks::{Config, Tasks};

const ROOT: SceneId = SceneId::from_raw(0);
const SWITCHER: SceneId = SceneId::from_raw(1);
const RED: SceneId = SceneId::from_raw(2);
const BLUE: SceneId = SceneId::from_raw(3);
const RADIANCE: SceneId = SceneId::from_raw(4);
const CROSSFADE: SceneId = SceneId::from_raw(5);
const OVER: SceneId = SceneId::from_raw(6);
const NUMBER: SceneId = SceneId::from_raw(7);

/// A generator of `color`, in linear light, premultiplied.
fn flat(color: &str) -> String {
    format!(
        r#"
```json5
{{
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}}}, role: "generator.output"}}],
}}
```

```wgsl
fn main(p: vec2f) -> vec4f {{
    return {color};
}}
```
"#
    )
}

const RADIANCE_GENERATOR: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "Radiance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    return vec4f(4.0, 2.0, 1.0, 1.0);
}
```
"#;

const NUMBER_GENERATOR: &str = r#"
```json5
{
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 {
    return 1.0;
}
```
"#;

const CROSSFADE_TRANSITION: &str = r#"
```json5
{
    inputs: [
        {id: "a", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "transition.from"},
        {id: "b", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "transition.to"},
        {id: "t", type: "Percentage", default: 0.5, role: "transition.progress"},
    ],
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "transition.output"}],
}
```

```wgsl
fn main() -> vec4f {
    return mix(a(), b(), t());
}
```
"#;

const OVER_BLEND: &str = r#"
```json5
{
    inputs: [
        {id: "over", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.over"},
        {id: "under", type: "Color", space: "linear_srgb", alpha: "Premultiplied", default: {r: 0, g: 0, b: 0, a: 1}, role: "blend.under", widget: "value"},
        {id: "opacity", type: "Percentage", default: 1, role: "blend.opacity"},
    ],
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.output"}],
}
```

```wgsl
fn main() -> vec4f {
    let above = over() * opacity();
    return above + under() * (1.0 - above.a);
}
```
"#;

fn brick_scene(id: SceneId, name: &str, text: &str) -> Scene {
    let source = BrickText::new(text.to_owned()).with_modules(SharedModuleResolver::none());
    Scene::from_source(id, name, SceneHashes::of_whole_source(0), source)
}

/// The scenes a Switcher's placements place.
fn scenes() -> Scenes {
    let mut scenes = Scenes::new();
    for (id, name, text) in [
        (RED, "Red", flat("vec4f(1.0, 0.0, 0.0, 1.0)")),
        (BLUE, "Blue", flat("vec4f(0.0, 0.0, 1.0, 1.0)")),
        (RADIANCE, "Radiance", RADIANCE_GENERATOR.to_owned()),
        (CROSSFADE, "Crossfade", CROSSFADE_TRANSITION.to_owned()),
        (OVER, "Over", OVER_BLEND.to_owned()),
        (NUMBER, "Number", NUMBER_GENERATOR.to_owned()),
    ] {
        scenes.insert_keeping_compiles(brick_scene(id, name, &text));
    }
    scenes
}

/// A placement of `scene`, of id `counter`, labelled `label`.
fn placement(counter: u64, scene: SceneId, label: &str) -> Placement {
    Placement::new(
        ScenePlacementId::new(1, counter),
        label,
        Placed::Scene(scene, PlacedAs::Scene),
        CompileTimeValues::new(),
    )
}

/// The layer `counter` at `order`, blending through Over, and through Crossfade where `fades`.
fn layer(counter: u64, order: f64, fades: bool) -> Layer {
    let nested = |input: SlotId, scene, label| {
        let placement = placement(100 + counter * 10 + u64::from(scene == OVER), scene, label);
        let output = SlotId::new("main").unwrap();
        (input, NestedUiPlacement { output, placement })
    };
    let mut nested_placements = BTreeMap::from([nested(blend_input(), OVER, "over")]);
    if fades {
        let (input, transition) = nested(transition_input(), CROSSFADE, "crossfade");
        nested_placements.insert(input, transition);
    }
    Layer {
        id: LayerId::new(2, counter),
        name: format!("layer {counter}"),
        order,
        nested: nested_placements,
    }
}

/// The column `counter`, unnamed.
fn column(counter: u64) -> GridColumn {
    GridColumn {
        id: GridColumnId::new(3, counter),
        name: None,
    }
}

/// A clip of `scene` in the column `column` of the layer `layer`, of id `counter`.
fn clip(layer: u64, column: u64, counter: u64, scene: SceneId) -> Clip {
    Clip {
        cell: GridCell {
            layer: LayerId::new(2, layer),
            column: GridColumnId::new(3, column),
        },
        placement: placement(counter, scene, &format!("clip {counter}")),
        while_hidden: None,
    }
}

fn switcher(layers: Vec<Layer>, clips: Vec<Clip>) -> Switcher {
    Switcher {
        scene: SWITCHER,
        settings: SwitcherSettings {
            columns: (0..3).map(column).collect(),
            while_hidden: WhileHidden::Resume,
        },
        layers,
        clips,
    }
}

/// `switcher` placed in a graph scene showing its image, compiled as the app compiles it.
fn compiled(switcher: Switcher) -> Result<Executable> {
    let mut scenes = scenes();
    let switcher = SwitcherScene::new(switcher, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        SWITCHER,
        "switcher",
        SceneHashes::of_whole_source(0),
        switcher,
    ));
    let output = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::IMAGE),
        archetype_part: None,
    };
    let graph = UiGraph::new(
        ROOT,
        vec![
            UiNode::new(
                NodeId::new(0, 1),
                "switcher",
                StoredKind::placing_scene(SWITCHER),
            ),
            UiNode::new(NodeId::new(0, 2), "image", StoredKind::Output(output)),
        ],
        vec![UiConnection::new(
            UiNodeIndex(0),
            "image",
            UiNodeIndex(1),
            GRAPH_UI_NODE_PIN,
        )?],
    );
    let (graph, warnings) = build_preview_graph(&graph, UiNodeIndex(1), &scenes)?;
    if let Some(warning) = warnings.into_iter().next() {
        return Err(warning);
    }
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(NAGA_STACK_SIZE),
        ..Config::default()
    })?;
    let compiled = tasks.run_and_wait("compile", |task| async move {
        compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    Ok(Arc::unwrap_or_clone(compiled?.executable))
}

/// Each column's clip in `switcher`, by its index in its clips.
fn clips_by_column(switcher: &OpSwitcher) -> Vec<Option<usize>> {
    switcher.columns.iter().map(|column| column.clip).collect()
}

/// Every switcher `executable` holds, in the order its functions run them.
fn switchers(executable: &Executable) -> Vec<OpSwitcher> {
    (executable.functions())
        .flat_map(|(_, function)| function.code.operations.clone())
        .filter_map(|operation| match operation {
            Operation::Switcher(switcher) => Some(switcher),
            _ => None,
        })
        .collect()
}

#[test]
fn a_layers_clips_sit_in_their_columns_an_empty_cell_between() {
    let executable = compiled(switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 0, 1, RED), clip(1, 2, 2, BLUE)],
    ))
    .unwrap();
    let [switcher] = switchers(&executable).try_into().unwrap();
    assert_eq!(clips_by_column(&switcher), [Some(0), None, Some(1)]);
    assert!(switcher.transition.is_none());
}

/// A clip sits at its column's place among the columns, wherever that is: a column moved or
/// inserted before it takes its clip along. Each column is named by its id, which what a layer
/// shows is kept under.
#[test]
fn a_clip_follows_its_column() {
    let mut reordered = switcher(vec![layer(1, 0.0, false)], vec![clip(1, 0, 1, RED)]);
    reordered.settings.columns = vec![column(2), column(0), column(1)];
    let executable = compiled(reordered).unwrap();
    let [switcher] = switchers(&executable).try_into().unwrap();
    assert_eq!(clips_by_column(&switcher), [None, Some(0), None]);
    let ids: Vec<_> = switcher.columns.iter().map(|column| column.id).collect();
    assert_eq!(
        ids,
        [2, 0, 1].map(|counter| column(counter).id.as_authored())
    );
}

/// A clip of a column a teammate removed meanwhile shows nowhere.
#[test]
fn a_clip_of_a_removed_column_shows_nowhere() {
    let executable = compiled(switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 7, 1, RED), clip(1, 1, 2, BLUE)],
    ))
    .unwrap();
    let [switcher] = switchers(&executable).try_into().unwrap();
    assert_eq!(clips_by_column(&switcher), [None, Some(0), None]);
}

/// A clip's call is kept under its placement, wherever it sits.
#[test]
fn a_clip_is_keyed_by_its_placement() {
    let in_column = |column| {
        let executable = compiled(switcher(
            vec![layer(1, 0.0, false)],
            vec![clip(1, column, 1, RED)],
        ))
        .unwrap();
        let [switcher] = switchers(&executable).try_into().unwrap();
        switcher.clips[0].key
    };
    assert_eq!(in_column(0), in_column(2));
}

/// Of two clips a merge put in one cell, the one of the smaller id shows.
#[test]
fn of_two_clips_in_one_cell_the_smaller_id_shows() {
    let executable = compiled(switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 0, 2, BLUE), clip(1, 0, 1, RED)],
    ))
    .unwrap();
    let [switcher] = switchers(&executable).try_into().unwrap();
    assert_eq!(switcher.clips.len(), 1);
    assert_eq!(switcher.clips[0].key, Key::of(&ScenePlacementId::new(1, 1)));
}

#[test]
fn a_layer_with_a_transition_crossfades_through_it() {
    let executable = compiled(switcher(
        vec![layer(1, 0.0, true)],
        vec![clip(1, 0, 1, RED), clip(1, 1, 2, BLUE)],
    ))
    .unwrap();
    let [switcher] = switchers(&executable).try_into().unwrap();
    assert!(switcher.transition.is_some());
}

/// The layers stack by their order, whatever order they are listed in: the bottom one's
/// switcher runs first, its image under the next one's.
#[test]
fn layers_stack_by_their_order() {
    let executable = compiled(switcher(
        vec![layer(1, 2.0, false), layer(2, 1.0, true)],
        vec![clip(1, 0, 1, RED), clip(2, 0, 2, BLUE)],
    ))
    .unwrap();
    let sites: Vec<_> = (switchers(&executable).into_iter())
        .map(|switcher| switcher.call_site)
        .collect();
    let site = |layer| Some(UiNodePath::of_ui_node(LayerId::new(2, layer).as_authored()));
    assert_eq!(sites, [site(2), site(1)]);
}

/// An empty Switcher, or one of empty layers, gives a transparent image.
#[test]
fn empty_layers_compile() {
    compiled(switcher(Vec::new(), Vec::new())).unwrap();
    compiled(switcher(vec![layer(1, 0.0, true)], Vec::new())).unwrap();
}

/// A clip giving `Radiance` is shown as a `Color` reader shows it, converted as any is.
#[test]
fn a_radiance_clip_is_converted() {
    compiled(switcher(
        vec![layer(1, 0.0, true)],
        vec![clip(1, 0, 1, RADIANCE), clip(1, 1, 2, RED)],
    ))
    .unwrap();
}

/// A clip of a scene giving no image is refused, naming it.
#[test]
fn a_clip_giving_no_image_is_refused() {
    let error = compiled(switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 0, 1, NUMBER)],
    ))
    .unwrap_err();
    assert!(error.to_string().contains("clip 1"), "{error}");
}

/// The values a layer holds are its Inspector's: its selection one of `None` and the columns,
/// `None` showing nothing - the negative column a switcher takes.
#[test]
fn a_layers_selection_starts_on_none_and_lists_the_columns() {
    let columns = [
        column(0),
        GridColumn {
            name: Some("Drop".to_owned()),
            ..column(1)
        },
    ];
    let options = selection_options(&columns);
    assert_eq!(options.len(), 3);
    assert!(options[0].as_int < 0);
    assert_eq!(options[2].shown(), "Drop");
    let inputs = layer_inputs(&columns).unwrap();
    let selection = &inputs[0].fields(Dimension::default()).default;
    assert_eq!(
        selection.as_ref().and_then(|value| match value {
            Value::Enum(selection) => selection.as_int(),
            _ => None,
        }),
        Some(options[0].as_int)
    );
}

/// The selection of the layer of the one switcher `switcher` compiles to, set to `selected` - an
/// option of the selection when it was set -, as the column its switcher shows: its place among
/// the columns, and the clip that place holds there.
fn shown_column(switcher: Switcher, selected: &EnumOption) -> (i64, Option<usize>) {
    let columns: Vec<String> = (switcher.settings.columns.iter())
        .map(|column| column.id.to_string())
        .collect();
    let executable = compiled(switcher).unwrap();
    let [op] = switchers(&executable).try_into().unwrap();
    // Among the conversions of an Enum by its label, the one of the columns'.
    let [selection] = (executable.functions())
        .flat_map(|(_, function)| function.code.operations.clone())
        .filter_map(|operation| match operation {
            Operation::Convert(convert) => match convert.conversion.value.value_type_step {
                Some(ValueTypeStep::EnumPosition(positions)) => Some(positions),
                _ => None,
            },
            _ => None,
        })
        .filter(|positions| *positions.labels == columns[..])
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let place = (selection.position_of(&EnumValue::from_option(selected))).unwrap();
    let clip = usize::try_from(place)
        .ok()
        .and_then(|place| op.columns.get(place)?.clip);
    (place, clip)
}

/// A selection names its column by its id: one removed on its left leaves it showing its clip.
#[test]
fn a_selection_keeps_its_column_when_one_on_its_left_is_removed() {
    let mut switcher = switcher(vec![layer(1, 0.0, false)], vec![clip(1, 2, 1, RED)]);
    let third = selection_options(&switcher.settings.columns)[3].clone();
    switcher.settings.columns.remove(0);
    assert_eq!(shown_column(switcher, &third), (1, Some(0)));
}

/// A selection of a column removed since shows nothing, as `None` does.
#[test]
fn a_selection_of_a_removed_column_shows_nothing() {
    let mut switcher = switcher(vec![layer(1, 0.0, false)], vec![clip(1, 1, 1, RED)]);
    let options = selection_options(&switcher.settings.columns);
    switcher.settings.columns.remove(0);
    assert_eq!(shown_column(switcher.clone(), &options[1]).0, -1);
    assert_eq!(shown_column(switcher, &options[0]).0, -1);
}

/// The value selecting a column is that column's option, `None` the first; one selecting a column
/// removed meanwhile selects nothing.
#[test]
fn a_selection_value_names_its_column() {
    let columns: Vec<GridColumn> = (0..3).map(column).collect();
    let options = selection_options(&columns);
    let option = |index: usize| Value::Enum(EnumValue::from_option(&options[index]));
    assert_eq!(selection_value(&columns, Some(columns[1].id)), option(2));
    assert_eq!(selection_value(&columns, None), option(0));
    let Value::Enum(removed) = selection_value(&columns[1..], Some(columns[0].id)) else {
        panic!("a selection is an Enum");
    };
    let read = EnumLabels {
        labels: (columns[1..].iter())
            .map(|column| column.id.to_string())
            .collect(),
        off_list: Some(-1),
    };
    assert_eq!(read.position_of(&removed).unwrap(), -1);
}

/// A clip whose layer or column another session removed is orphaned: it sits in no cell.
#[test]
fn a_clip_out_of_the_grid_is_orphaned() {
    let switcher = switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 0, 1, RED), clip(1, 7, 2, RED), clip(9, 0, 3, RED)],
    );
    let orphaned: Vec<_> = (switcher.orphaned_clips())
        .map(|clip| clip.placement.id)
        .collect();
    assert_eq!(
        orphaned,
        [2, 3].map(|counter| ScenePlacementId::new(1, counter))
    );
}

/// Of the clips a merge put in one cell, the one of the smaller id wins it, whatever their order.
#[test]
fn the_clip_of_the_smaller_id_wins_its_cell() {
    let switcher = switcher(
        vec![layer(1, 0.0, false)],
        vec![clip(1, 0, 3, RED), clip(1, 0, 1, BLUE), clip(1, 0, 2, RED)],
    );
    let winning = switcher.clips_winning_their_cell();
    assert_eq!(winning.len(), 1);
    let winner = winning.values().next().unwrap();
    assert_eq!(winner.placement.id, ScenePlacementId::new(1, 1));
}

/// Each change of what compiling a Switcher reads changes its compile hash, so the app compiles
/// it again; a column's name, and a layer's order moving no layer, read by its simulation or by
/// nothing, do not.
#[test]
fn the_compile_hash_follows_what_compiles() {
    let base = || {
        switcher(
            vec![layer(1, 0.0, true), layer(2, 1.0, false)],
            vec![clip(1, 0, 1, RED), clip(2, 1, 2, BLUE)],
        )
    };
    let hash = base().compile_hash();
    let value = || (SlotId::new("x").unwrap(), Value::Number(NumberValue(1.0)));
    let blend = || blend_input();
    let changes: Vec<(&str, Box<dyn Fn(&mut Switcher)>)> = vec![
        ("its scene", Box::new(|switcher| switcher.scene = ROOT)),
        (
            "its while hidden",
            Box::new(|switcher| switcher.settings.while_hidden = WhileHidden::Restart),
        ),
        (
            "its columns' order",
            Box::new(|switcher| switcher.settings.columns.swap(0, 1)),
        ),
        (
            "a column added",
            Box::new(|switcher| switcher.settings.columns.push(column(5))),
        ),
        (
            "a layer's name",
            Box::new(|switcher| switcher.layers[0].name = "renamed".to_owned()),
        ),
        (
            "the layers' stacking",
            Box::new(|switcher| switcher.layers[0].order = 2.0),
        ),
        (
            "a layer's transition",
            Box::new(|switcher| {
                switcher.layers[0].nested.remove(&transition_input());
            }),
        ),
        (
            "a value of a layer's blend",
            Box::new(move |switcher| {
                let blend = switcher.layers[0].nested.get_mut(&blend()).unwrap();
                blend.placement.values.extend([value()]);
            }),
        ),
        (
            "a clip's cell",
            Box::new(|switcher| switcher.clips[0].cell.column = column(2).id),
        ),
        (
            "a clip's while hidden",
            Box::new(|switcher| switcher.clips[0].while_hidden = Some(WhileHidden::Restart)),
        ),
        (
            "a clip's scene",
            Box::new(|switcher| {
                switcher.clips[0].placement.placed = Placed::Scene(BLUE, PlacedAs::Scene);
            }),
        ),
        (
            "a clip's value",
            Box::new(move |switcher| switcher.clips[0].placement.values.extend([value()])),
        ),
        (
            "a clip's id",
            Box::new(|switcher| switcher.clips[0].placement.id = ScenePlacementId::new(1, 9)),
        ),
    ];
    for (change, apply) in changes {
        let mut changed = base();
        apply(&mut changed);
        assert_ne!(changed.compile_hash(), hash, "{change}");
    }
    let mut renamed = base();
    renamed.settings.columns[0].name = Some("Drop".to_owned());
    renamed.layers[0].order = 0.5;
    assert_eq!(renamed.compile_hash(), hash);
}
