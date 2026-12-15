//! The scenario calibrating the weights of `worth_baking`'s cost model (`compiler`'s
//! `shader_interface/cost.rs` and `worth_baking.rs`): a function of growing cost - a loop,
//! `iterations` long, of two transcendentals or of arithmetic only - read by a Brick averaging it
//! at growing taps on a square grid, read procedurally (its UiNode's bake switch at Never) or
//! baked (at Always), at 4K (`config.json5`) so the GPU time is the shaders', at its full clock -
//! heavy on a software GPU, so an `_extras` group. Its sources only differ by what the bench
//! times them at (`cargo bench -p tests -- --group _extras_bake_cost`): the warm first frame's
//! GPU time, every op computing again. A procedural source's time over its taps gives what one
//! evaluation of its function costs: the long loop's less the short one's what an iteration
//! costs, the transcendental loop's less the arithmetic one's what a transcendental costs over an
//! instruction. A baked source's time over its taps gives what a baked read costs.
//!
//! What it checks is only that each source renders: what it is for is its time, which no
//! reference would say anything about.

use crate::Result;
use crate::coollab_tests::{Project, image_output_node, ui_node, wire};
use crate::run_tests::CheckRun;
use crate::test_definition::Authored;
use compiler::BakeSetting;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BrickText, GRAPH_UI_NODE_PIN, PlacedScene, StoredKind, shipped_modules};
use scene_format::{Scene, SceneHashes, SceneId, Scenes};
use utils::OptionExt;

const HEAVY: SceneId = SceneId::from_raw(1);
const AVERAGED: SceneId = SceneId::from_raw(2);

/// A short function, and a long one.
const CHEAP: u32 = 4;
const HEAVY_ITERATIONS: u32 = 64;

pub fn test_cheap_at_1_procedural() -> Result<Project> {
    project(CHEAP, 1, BakeSetting::Never)
}
pub fn test_cheap_at_9_procedural() -> Result<Project> {
    project(CHEAP, 3, BakeSetting::Never)
}
pub fn test_cheap_at_25_procedural() -> Result<Project> {
    project(CHEAP, 5, BakeSetting::Never)
}
pub fn test_heavy_at_1_procedural() -> Result<Project> {
    project(HEAVY_ITERATIONS, 1, BakeSetting::Never)
}
pub fn test_heavy_at_9_procedural() -> Result<Project> {
    project(HEAVY_ITERATIONS, 3, BakeSetting::Never)
}
pub fn test_heavy_at_25_procedural() -> Result<Project> {
    project(HEAVY_ITERATIONS, 5, BakeSetting::Never)
}
pub fn test_arithmetic_at_1_procedural() -> Result<Project> {
    project_of(arithmetic(HEAVY_ITERATIONS), 1, BakeSetting::Never)
}
pub fn test_arithmetic_at_9_procedural() -> Result<Project> {
    project_of(arithmetic(HEAVY_ITERATIONS), 3, BakeSetting::Never)
}
pub fn test_arithmetic_at_25_procedural() -> Result<Project> {
    project_of(arithmetic(HEAVY_ITERATIONS), 5, BakeSetting::Never)
}
pub fn test_cheap_at_1_baked() -> Result<Project> {
    project(CHEAP, 1, BakeSetting::Always)
}
pub fn test_cheap_at_9_baked() -> Result<Project> {
    project(CHEAP, 3, BakeSetting::Always)
}
pub fn test_cheap_at_25_baked() -> Result<Project> {
    project(CHEAP, 5, BakeSetting::Always)
}
pub fn test_heavy_at_1_baked() -> Result<Project> {
    project(HEAVY_ITERATIONS, 1, BakeSetting::Always)
}
pub fn test_heavy_at_9_baked() -> Result<Project> {
    project(HEAVY_ITERATIONS, 3, BakeSetting::Always)
}
pub fn test_heavy_at_25_baked() -> Result<Project> {
    project(HEAVY_ITERATIONS, 5, BakeSetting::Always)
}
/// Enough reads that the frame keeps the GPU at its full clock, which a light frame may not reach.
pub fn test_heavy_at_81_baked() -> Result<Project> {
    project(HEAVY_ITERATIONS, 9, BakeSetting::Always)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    run.advance_to(0)?;
    Ok(())
}

/// The function of `iterations` rounds of two transcendentals read by the average of its values on
/// a grid of `side` by `side` taps, its UiNode's bake switch at `bake`.
fn project(iterations: u32, side: u32, bake: BakeSetting) -> Result<Project> {
    project_of(heavy_function(iterations), side, bake)
}

/// [`project`] of the Brick `function`.
fn project_of(function: String, side: u32, bake: BakeSetting) -> Result<Project> {
    let mut heavy = ui_node("heavy", StoredKind::Scene(PlacedScene::new(HEAVY)));
    (heavy
        .placement_mut()
        .internal_context("the heavy function places no scene")?
        .quality)
        .bake_setting = bake;
    let graph = UiGraph::new(
        SceneId::from_raw(0),
        vec![
            heavy,
            ui_node("averaged", StoredKind::Scene(PlacedScene::new(AVERAGED))),
            image_output_node()?,
        ],
        vec![
            wire(0, "main", 1, "image")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(brick(HEAVY, "heavy", function));
    scenes.insert_keeping_compiles(brick(AVERAGED, "averaged", averaged(side)));
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}

fn brick(id: SceneId, name: &str, text: String) -> Scene {
    let hashes = SceneHashes::of_whole_source(utils::stable_hash(&text));
    let source = BrickText::new(text).with_modules(shipped_modules());
    Scene::from_source(id, name, hashes, source)
}

/// A colour of a position costing `iterations` rounds of two transcendentals.
fn heavy_function(iterations: u32) -> String {
    function_of_rounds(iterations, "sin(v * 1.7 + p.y) * cos(v - p.x)")
}

/// A colour of a position costing `iterations` rounds of arithmetic, about as many instructions
/// as [`heavy_function`]'s besides its transcendentals.
fn arithmetic(iterations: u32) -> String {
    function_of_rounds(iterations, "fract(v * 1.7 + p.y) * (v - p.x)")
}

/// A colour of a position costing `iterations` rounds of `round`, a new `v` of `v` and `p`.
fn function_of_rounds(iterations: u32, round: &str) -> String {
    format!(
        r#"
```json5
{{
    inputs: [],
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "srgb", alpha: "Straight"}}}}, role: "generator.output"}}],
}}
```

```wgsl
fn main(p: vec2f) -> vec4f {{
    var v = p.x;
    for (var i = 0; i < {iterations}; i++) {{
        v = {round};
    }}
    return vec4f(v * 0.5 + 0.5, fract(p.x), fract(p.y), 1.0);
}}
```
"#
    )
}

/// The average of its image on a grid of `side` by `side` taps around each point.
fn averaged(side: u32) -> String {
    format!(
        r#"
```json5
{{
    inputs: [
        {{id: "image", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "srgb", alpha: "Straight"}}}}, bounds: {{dilate: "0.05"}}}},
    ],
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "srgb", alpha: "Straight"}}}}, role: "generator.output"}}],
}}
```

```wgsl
fn main(p: vec2f) -> vec4f {{
    var sum = vec4f(0.0);
    for (var x = 0; x < {side}; x++) {{
        for (var y = 0; y < {side}; y++) {{
            let offset = vec2f(f32(x), f32(y)) - f32({side} - 1) * 0.5;
            sum += image(p + offset * 0.01);
        }}
    }}
    return sum / f32({side} * {side});
}}
```
"#
    )
}
