use super::bricks::{brick_scene, shown_last};
use super::*;
use crate::BrickText;
use slots::BridgeStep;

const FUNCTION_TO_CURVE_ID: SceneId = SceneId::from_raw(90);
const CURVE_TO_SHAPE_ID: SceneId = SceneId::from_raw(91);
const WAVE_ID: SceneId = SceneId::from_raw(92);
const LISSAJOUS_ID: SceneId = SceneId::from_raw(93);
const STROKE_ID: SceneId = SceneId::from_raw(94);

/// A function of a number.
const WAVE: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Number"], returns: "Number"}, role: "generator.output"}],
}
```

```wgsl
fn main(x: f32) -> f32 {
    return sin(x * 6.28);
}
```
"#;

/// A curve.
const LISSAJOUS: &str = r#"
```json5
{
    outputs: [{id: "main", type: {parameters: ["Percentage"], returns: "Position2D"}, role: "generator.output"}],
}
```

```wgsl
fn main(t: f32) -> vec2f {
    return vec2f(sin(t * 18.0), cos(t * 12.0));
}
```
"#;

/// What takes a shape.
const STROKE: &str = r#"
```json5
{
    inputs: [
        {id: "shape", type: "SignedDistance", role: "modifier.input"},
        {id: "thickness", type: "Number", default: 0.05},
    ],
    outputs: [{id: "main", type: "SignedDistance", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 {
    return abs(shape()) - thickness();
}
```
"#;

fn shipped_text(step: BridgeStep) -> &'static str {
    match step {
        BridgeStep::FunctionToCurve => {
            include_str!(
                "../../../../../../apps/editor/res/Library/Curves/Function to Curve.clbbrick"
            )
        }
        BridgeStep::CurveToShape => {
            include_str!("../../../../../../apps/editor/res/Library/Curves/Curve to Shape.clbbrick")
        }
    }
}

fn step_id(step: BridgeStep) -> SceneId {
    match step {
        BridgeStep::FunctionToCurve => FUNCTION_TO_CURVE_ID,
        BridgeStep::CurveToShape => CURVE_TO_SHAPE_ID,
    }
}

/// The shipped Brick of `step`.
fn shipped_step(step: BridgeStep) -> Scene {
    let source =
        BrickText::new(shipped_text(step).to_owned()).with_modules(crate::shipped_modules());
    Scene::from_source(
        step_id(step),
        step.name(),
        SceneHashes::of_whole_source(0),
        source,
    )
}

/// The shipped bridges' scenes, the Wave, the Lissajous and the Stroke.
fn bridge_scenes() -> Scenes {
    let mut scenes = scenes();
    for step in BridgeStep::ALL {
        scenes.insert_keeping_compiles(shipped_step(step));
    }
    for (id, name, text) in [
        (WAVE_ID, "Wave", WAVE),
        (LISSAJOUS_ID, "Lissajous", LISSAJOUS),
        (STROKE_ID, "Stroke", STROKE),
    ] {
        scenes.insert_keeping_compiles(brick_scene(id, name, text));
    }
    scenes
}

/// `source` wired from its output `main` into the Stroke's shape, the Stroke shown, the graph
/// resolving each bridge's entries to the scenes above.
fn into_a_stroke(source: SceneId) -> Previewed {
    let mut previewed = shown_last(
        vec![ui_node(source, "source"), ui_node(STROKE_ID, "stroke")],
        vec![connection(0, "main", 1, "shape")],
    );
    previewed.graph.owned_entry_copies = BridgeStep::ALL
        .into_iter()
        .map(|step| (step.entry(), step_id(step)))
        .collect();
    previewed
}

/// The ids of the steps of the bridge of the one wire of `graph`.
fn bridge_step_ids(graph: &UiGraph) -> Vec<ScenePlacementId> {
    let [wire] = &graph.connections[..] else {
        return Vec::new();
    };
    wire.bridge.values().map(|step| step.id).collect()
}

/// The scenes of the steps of the bridge of the one wire of `graph`, by their hop in it.
fn bridge_step_scenes(graph: &UiGraph) -> BTreeMap<u8, SceneId> {
    let [wire] = &graph.connections[..] else {
        return BTreeMap::new();
    };
    (wire.bridge.iter())
        .filter_map(|(hop, step)| Some((*hop, step.placed.scene()?)))
        .collect()
}

/// Each bridge's steps are what the shipped entries declare: the input playing `modifier.input`
/// takes what the step says, the output playing `modifier.output` gives it.
#[test]
fn each_bridge_step_is_what_its_shipped_entry_declares() {
    for step in BridgeStep::ALL {
        let scene = shipped_step(step);
        let interface = scene.interface().ready_or_error().unwrap();
        let (input, output) = bridge_step_pins(interface).unwrap();
        let declared = |slot_type: SlotType| slot_type.as_leaf().cloned();
        let input_type = interface
            .input(input.as_str())
            .unwrap()
            .contract
            .slot_type();
        let output_type = (interface.outputs.iter())
            .find(|candidate| candidate.contract.id == output)
            .unwrap()
            .contract
            .slot_type();
        assert_eq!(declared(input_type), Some(step.input_type()), "{step:?}");
        assert_eq!(declared(output_type), Some(step.output_type()), "{step:?}");
        assert_eq!(
            step.entry().to_string(),
            format!("coollab::{}", step.name())
        );
    }
}

/// A function of a number wired straight into a shape is routed through Function to Curve, then
/// Curve to Shape, placed nested in its wire: the graph compiles.
#[test]
fn a_function_of_a_number_into_a_shape_compiles_through_both_scenes() {
    let scenes = bridge_scenes();
    let previewed = into_a_stroke(WAVE_ID);
    let mut placed = previewed.graph.clone();
    place_planned(&mut placed, &scenes, None).unwrap();
    assert_eq!(
        bridge_step_scenes(&placed),
        BTreeMap::from([(0, FUNCTION_TO_CURVE_ID), (1, CURVE_TO_SHAPE_ID)])
    );
    compile_against(&previewed, &scenes).unwrap();
}

/// The steps nested in a wire are part of what its graph compiles: a change of one recompiles it.
#[test]
fn a_wire_s_bridge_steps_are_compiled_with_its_graph() {
    let scenes = bridge_scenes();
    let mut graph = into_a_stroke(LISSAJOUS_ID).graph;
    place_planned(&mut graph, &scenes, None).unwrap();
    let before = graph.compile_hash();
    let step = graph.connections[0].bridge.get_mut(&0).unwrap();
    step.placed = Placed::Scene(FUNCTION_TO_CURVE_ID, PlacedAs::Scene);
    assert_ne!(graph.compile_hash(), before);
}

/// Without the steps of its bridge placed, a bridged wire is refused.
#[test]
fn a_bridged_wire_without_its_scenes_placed_is_refused() {
    let scenes = bridge_scenes();
    let previewed = into_a_stroke(LISSAJOUS_ID);
    assert!(build_preview_graph(&previewed.graph, previewed.shown, &scenes).is_err());
}

/// The steps a wire holds follow what it plugs through: kept while another source still plugs
/// through the same bridge, replaced when another bridge applies, removed with the wire.
#[test]
fn the_steps_a_wire_holds_follow_its_bridge() {
    let scenes = bridge_scenes();
    let mut graph = into_a_stroke(WAVE_ID).graph;
    place_planned(&mut graph, &scenes, None).unwrap();
    let placed_ids = bridge_step_ids(&graph);
    assert_eq!(placed_ids.len(), 2);

    // Another function of a number: the same UiNodes.
    graph.nodes.push(ui_node(WAVE_ID, "another wave"));
    graph.connections[0].from = UiNodeIndex(graph.nodes.len() - 1);
    place_planned(&mut graph, &scenes, None).unwrap();
    assert_eq!(bridge_step_ids(&graph), placed_ids);

    // A curve: Curve to Shape alone.
    graph.nodes.push(ui_node(LISSAJOUS_ID, "lissajous"));
    graph.connections[0].from = UiNodeIndex(graph.nodes.len() - 1);
    place_planned(&mut graph, &scenes, None).unwrap();
    assert_eq!(
        bridge_step_scenes(&graph),
        BTreeMap::from([(0, CURVE_TO_SHAPE_ID)])
    );

    graph.connections.clear();
    place_planned(&mut graph, &scenes, None).unwrap();
    assert!(bridge_step_scenes(&graph).is_empty());
}

/// The steps of a bridge are held at their hop whatever order they arrive in: three arriving last
/// first are routed through first to last.
#[test]
fn a_bridge_s_steps_arriving_out_of_order_are_held_in_order() {
    let mut graph = into_a_stroke(WAVE_ID).graph;
    let node = graph.nodes[1].id();
    let input = SlotId::new("shape").unwrap();
    let scenes = [WAVE_ID, LISSAJOUS_ID, STROKE_ID];
    for hop in [2, 1, 0] {
        let scene = scenes[usize::from(hop)];
        let held = HeldToPlace {
            id: bridge_step_id(node, &input, hop, scene),
            name: format!("step {hop}"),
            scene,
            held_by: HeldBy::BridgeStep {
                wire: WireInto {
                    node,
                    input: input.clone(),
                },
                hop,
            },
        };
        super::super::owned::hold(&mut graph, &held).unwrap();
    }
    let routed: Vec<SceneId> = (graph.connections[0].bridge.values())
        .filter_map(|step| step.placed.scene())
        .collect();
    assert_eq!(routed, scenes);
}
