use super::*;
use crate::particle_scene::{ParticleRules, ParticleScene, ParticleSceneSettings, ParticleScenes};
use crate::ui_graph::NodeId;
use crate::ui_graph::UiConnection;
use crate::ui_graph::tests::{PACK, particle_rule, with_pack, with_pack_of};
use crate::ui_graph::{ImplicitRenderer, UiGraph, UiNodeIndex, place_owned_defaults};
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{BrickText, BuiltInScene, PlacedScene, RuleCall, StoredKind, TableUse};
use crate::{built_in_scenes, shipped_modules};
use compiler::hir_graph::HirGraph;
use compiler::particles::ParticleShape;
use compiler::particles::{
    ColumnOverride, Conflict, Dimension, HirParticleSystem, drive_toggle_id,
};
use compiler::{CompileDebugOptions, SharedModuleResolver};
use runtime::operations::prelude::{DataFunction, Operation};
use runtime::{AuthoredId, UiNodePath, ValueKey};
use scene_format::{FileOnDisk, Scene, SceneHashes, SceneId, Scenes};
use shader_utils::NAGA_STACK_SIZE;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{ElementRole, Interface, LibraryEntryId, Role, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use table::{ColumnDeclaration, RowsLocation, TableSource};
use tasks::{Config, Tasks};
use utils::{Result, user_error};

const SCENE: SceneId = SceneId::from_raw(10);
const SPRAY: SceneId = SceneId::from_raw(11);
const SPRITES: SceneId = SceneId::from_raw(12);
const WORDS: SceneId = SceneId::from_raw(13);
/// The copies of the shipped Soft Shape and Particle Shape, what a Sprites draws by default.
const SOFT_SHAPE: SceneId = SceneId::from_raw(30);
const PARTICLE_SHAPE: SceneId = SceneId::from_raw(31);

/// A spawner, its force asking for at least 60 steps a second.
const SPRAY_RULE: &str = r#"
```json5
{
    inputs: [{id: "speed", type: "Number", default: 1.5}],
    outputs: [
        {role: "emit_count"},
        {role: "spawn", type: {parameters: [{role: "element_id"}], returns: {role: "velocity"}}},
        {role: "force", force: {min_rate_hz: 60}},
    ],
}
```

```wgsl
fn emit_count() -> u32 { return 2u; }
fn spawn(element_id: u32) -> Vector { var up = Vector(); up.y = speed(); return up; }
fn force() -> Vector { return Vector(); }
```
"#;

fn rules() -> ParticleRules {
    ParticleRules::from([(SPRAY, Ok(particle_rule(SPRAY_RULE).into()))])
}

fn scenes() -> Scenes {
    let sprites: &BuiltInScene = (built_in_scenes().iter())
        .find(|scene| scene.id == "particles.sprites")
        .unwrap();
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(
        Scene::from_source(
            SPRITES,
            "sprites",
            SceneHashes::of_whole_source(0),
            sprites.source(),
        )
        .with_owned_entry_copies(DRAWN_BY_DEFAULT.clone()),
    );
    for (id, name, text) in [
        (
            SOFT_SHAPE,
            "Soft Shape",
            include_str!("../../../../../../apps/editor/res/Library/Shapes/Soft Shape.clbbrick"),
        ),
        (
            PARTICLE_SHAPE,
            "Particle Shape",
            include_str!(
                "../../../../../../apps/editor/res/Library/Particles/Particle Shape.clbbrick"
            ),
        ),
    ] {
        let source = BrickText::new(text.to_owned()).with_modules(shipped_modules());
        let hashes = SceneHashes::of_whole_source(0);
        scenes.insert_keeping_compiles(Scene::from_source(id, name, hashes, source));
    }
    let words = TableSource {
        columns: vec![
            ColumnDeclaration {
                id: SlotId::new("text").unwrap(),
                value_type: ValueType::Text,
                alpha: None,
                role: None,
                label: None,
            },
            ColumnDeclaration {
                id: SlotId::new("at").unwrap(),
                value_type: ValueType::Vector2,
                alpha: None,
                role: Some(Role::Element(ElementRole::Position)),
                label: None,
            },
            ColumnDeclaration {
                id: SlotId::new("weight").unwrap(),
                value_type: ValueType::Number,
                alpha: None,
                role: None,
                label: None,
            },
        ],
        rows: RowsLocation::Csv(FileOnDisk {
            path: "words.csv".into(),
            content_hash: None,
        }),
    };
    let hashes = SceneHashes::of_whole_source(1);
    scenes.insert_keeping_compiles(Scene::from_source(WORDS, "words", hashes, words));
    scenes
}

fn graph(nodes: Vec<StoredKind>) -> UiGraph {
    UiGraph::of_kinds(SCENE, nodes)
}

/// The preview of `parts`, its graph holding what its document would own: the defaults of its
/// UiNodes' inputs, and the renderer drawing it while it places none, [`SPRITES`] when its scenes
/// hold it.
fn build_particle_preview_graph(
    parts: ParticleSceneParts,
) -> Result<(HirGraph, Vec<utils::Error>)> {
    let mut ui_graph = parts.ui_graph.clone();
    let implicit = (parts.scenes.name(SPRITES).is_some()).then_some(ImplicitRenderer {
        particle_scene: ui_graph.scene,
        renderer: SPRITES,
    });
    place_owned_defaults(&mut ui_graph, parts.scenes, implicit)?;
    super::build_particle_preview_graph(ParticleSceneParts {
        ui_graph: &ui_graph,
        ..parts
    })
}

fn interface(ui_graph: &UiGraph) -> Result<Interface> {
    scene_interface(parts(ui_graph, &scenes(), &rules(), &ParticleScenes::new()))
}

fn scene_interface(parts: ParticleSceneParts) -> Result<Interface> {
    particle_scene_interface(&ParticleSystemUiNodes::of(parts))
}

/// A 2D particle scene's settings, its particles disks.
fn disks() -> ParticleSceneSettings {
    ParticleSceneSettings {
        dimension: Dimension::Two,
        shape: ParticleShape::Disk,
    }
}

/// A 2D particle scene of disks of `ui_graph`, placing `scenes`, `rules` and the particle scenes
/// `packs`.
fn parts<'a>(
    ui_graph: &'a UiGraph,
    scenes: &'a Scenes,
    rules: &'a ParticleRules,
    packs: &'a ParticleScenes,
) -> ParticleSceneParts<'a> {
    ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        packs,
        settings: disks(),
    }
}

/// What the default sprite of a Sprites names resolves to, as a project resolves it: the copies
/// [`scenes`] holds.
static DRAWN_BY_DEFAULT: LazyLock<BTreeMap<LibraryEntryId, SceneId>> = LazyLock::new(|| {
    BTreeMap::from([
        ("coollab::Soft Shape".parse().unwrap(), SOFT_SHAPE),
        ("coollab::Particle Shape".parse().unwrap(), PARTICLE_SHAPE),
    ])
});

/// A pool gives its image first, an Image Generator's, then its Table, its deaths Table and the
/// event of its finishing, and
/// takes its minimum rate, by default asking for nothing more than its rules, whose
/// rate is folded in apart.
#[test]
fn a_pool_takes_its_minimum_rate_on_top_of_its_rules() {
    let ui_graph = graph(vec![StoredKind::Rule(RuleCall { entry: SPRAY })]);
    let interface = interface(&ui_graph).unwrap();
    let min_rate = interface.input(MIN_RATE_INPUT).unwrap();
    assert_eq!(
        min_rate.fields(Dimension::Two).default,
        Some(Value::Frequency(FrequencyValue(0.0)))
    );
    assert_eq!(
        ParticleSystemUiNodes::of(parts(
            &ui_graph,
            &scenes(),
            &rules(),
            &ParticleScenes::new()
        ))
        .rules_min_rate(),
        Some(FrequencyValue(60.0))
    );
    let outputs: Vec<&str> = (interface.outputs.iter())
        .map(|output| output.contract.id.as_str())
        .collect();
    assert_eq!(outputs, ["image", "particles", "deaths", "finished"]);
}

/// With no renderer placed, the sprite renderer draws the particles at
/// all its defaults: the scene gives an image, which its preview shows.
#[test]
fn a_scene_with_no_renderer_draws_its_particles_as_sprites() {
    let ui_graph = graph(vec![StoredKind::Rule(RuleCall { entry: SPRAY })]);
    let interface = interface(&ui_graph).unwrap();
    let image = (interface.outputs.iter()).find(|output| output.contract.id.as_str() == "image");
    assert!(
        image
            .unwrap()
            .contract
            .slot_type()
            .is_function_of_a_position_2d()
    );
    let (graph, warnings) = build_particle_preview_graph(parts(
        &ui_graph,
        &scenes(),
        &rules(),
        &ParticleScenes::new(),
    ))
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (_, shown) = &graph.outputs()[0];
    assert!(
        shown
            .pin_type()
            .as_data_slot()
            .is_some_and(SlotType::is_function_of_a_position_2d)
    );
    compile(graph);
}

fn compile(graph: HirGraph) -> runtime::operations::Executable {
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap();
    let compiled = tasks.run_and_wait("compile", |task| async move {
        compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    Arc::unwrap_or_clone(compiled.unwrap().executable)
}

/// A renderer inside draws the system's particles, wired by nobody, and
/// its image is the scene's too; shown on its own, the scene shows it,
/// and a rule's input left unwired reads the entry of its UiNode's.
#[test]
fn a_renderer_draws_the_particles_unwired_and_gives_its_image() {
    let ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::Scene(PlacedScene::new(SPRITES)),
    ]);
    let interface = interface(&ui_graph).unwrap();
    assert!((interface.outputs.iter()).any(|output| output.contract.id.as_str() == "image"));

    let (graph, warnings) = build_particle_preview_graph(parts(
        &ui_graph,
        &scenes(),
        &rules(),
        &ParticleScenes::new(),
    ))
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let executable = compile(graph);
    let read_from_the_rule = (executable.stored_reads().unwrap().iter()).any(|read| {
        matches!(&read.key, ValueKey::AuthoredValue { of: node, slot, .. }
                if *node == AuthoredId::new(0, 1) && slot.to_string() == "speed")
    });
    assert!(read_from_the_rule);
}

/// A Sprites fed a Table by a wire draws that Table, not the scene's
/// particles: it is no renderer, and the implicit one draws the scene.
/// Unwired, it is the renderer.
#[test]
fn only_an_unwired_renderer_draws_the_particles() {
    let mut ui_graph = graph(vec![
        StoredKind::Scene(PlacedScene::new(WORDS)),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::Scene(PlacedScene::new(SPRITES)),
    ]);
    let (scenes, rules, packs) = (scenes(), rules(), ParticleScenes::new());
    let renderers = |ui_graph: &UiGraph| {
        let system = ParticleSystemUiNodes::of(parts(ui_graph, &scenes, &rules, &packs));
        (system.renderers())
            .map(|(member, _)| member.index)
            .collect::<Vec<_>>()
    };
    assert_eq!(renderers(&ui_graph), [UiNodeIndex(2)]);
    ui_graph.connections.push(UiConnection {
        from: UiNodeIndex(0),
        from_output: SlotPath::of_slot(SlotId::new("table").unwrap()),
        to: UiNodeIndex(2),
        to_input: SlotPath::of_slot(SlotId::new("particles").unwrap()),
        conversion: None,
    });
    assert!(renderers(&ui_graph).is_empty());
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}

/// Two renderers each drawing the particles passing its filter draw into
/// the scene's one image, which its preview shows; a condition that does
/// not compile is the user's error, on its renderer.
#[test]
fn two_filtered_renderers_draw_into_one_image() {
    let mut ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::Scene(PlacedScene::new(SPRITES)),
        StoredKind::Scene(PlacedScene::new(SPRITES)),
    ]);
    for (index, condition) in [(1, "position.x < 0.0"), (2, "position.x >= 0.0")] {
        ui_graph.nodes[index].filter.condition = Some(condition.to_owned());
    }
    let both = interface(&ui_graph).unwrap();
    let images = (both.outputs.iter())
        .filter(|output| output.contract.slot_type().is_function_of_a_position_2d())
        .count();
    assert_eq!(images, 1);
    let (graph, warnings) = build_particle_preview_graph(parts(
        &ui_graph,
        &scenes(),
        &rules(),
        &ParticleScenes::new(),
    ))
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);

    ui_graph.nodes[2].filter.condition = Some("position.x >=".to_owned());
    let error = interface(&ui_graph).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert_eq!(
        error.find_all::<AuthoredId>().last().copied(),
        Some(&AuthoredId::new(0, 3))
    );
}

/// `nodes` after a Table of words, wired into each population and Table
/// spawner among them.
fn graph_of_words(nodes: Vec<StoredKind>) -> UiGraph {
    let mut kinds = vec![StoredKind::Scene(PlacedScene::new(WORDS))];
    kinds.extend(nodes);
    let mut ui_graph = graph(kinds);
    ui_graph.connections = (ui_graph.nodes.iter().enumerate())
        .filter(|(_, node)| matches!(node.kind, UiNodeKind::TableOfParticles(_)))
        .map(|(index, _)| UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new("table").unwrap()),
            to: UiNodeIndex(index),
            to_input: SlotPath::of_slot(graph_ui_node_pin_id()),
            conversion: None,
        })
        .collect();
    ui_graph
}

fn population() -> StoredKind {
    TableUse::Population.kind()
}

/// Its particles are the rows of one Table: the user's error, pointing
/// at the populations.
#[test]
fn two_populations_are_refused() {
    let error = interface(&graph_of_words(vec![population(), population()])).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert!(error.find::<AuthoredId>().is_some());
}

/// A population keeps its particles: a spawner beside it is the user's
/// error, pointing at the spawner, never ours.
#[test]
fn a_spawner_beside_a_population_is_refused() {
    let ui_graph = graph_of_words(vec![
        population(),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
    ]);
    let error = interface(&ui_graph).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    // The outermost UiNode attached, which the editor locates the error at.
    let located = error.find_all::<AuthoredId>().last().copied();
    assert_eq!(located, Some(&AuthoredId::new(0, 3)));
}

/// A disabled population is left out, kept with its wiring: its spawner
/// makes a pool, which gives the event of its finishing.
#[test]
fn a_disabled_population_is_left_out() {
    let mut ui_graph = graph_of_words(vec![
        population(),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
    ]);
    ui_graph.nodes[1].enabled = false;
    let interface = interface(&ui_graph).unwrap();
    assert!((interface.outputs.iter()).any(|output| output.contract.id.as_str() == "finished"));
}

/// A Table spawner of the words makes a pool of the Table wired into it,
/// no spawner rule needed: the scene gives its deaths Table and the event
/// of its finishing, and its preview compiles, warning on the Table
/// spawner that the words are left out of the particle Table.
#[test]
fn a_table_spawner_makes_a_pool_of_the_table_wired_into_it() {
    let ui_graph = graph_of_words(vec![table_spawner()]);
    let interface = interface(&ui_graph).unwrap();
    for output in ["deaths", "finished"] {
        assert!(
            (interface.outputs.iter()).any(|slot| slot.contract.id.as_str() == output),
            "{output}"
        );
    }
    let (graph, warnings) = build_particle_preview_graph(parts(
        &ui_graph,
        &scenes(),
        &rules(),
        &ParticleScenes::new(),
    ))
    .unwrap();
    let [warning] = &warnings[..] else {
        panic!("{warnings:?}");
    };
    assert_eq!(
        warning.find::<AuthoredId>(),
        Some(&ui_graph.nodes[1].id().as_authored())
    );
    compile(graph);
}

/// A filter's condition reads the columns a Table spawner's particles
/// copy from their rows by their name - a rule's and a renderer's - and
/// the preview compiles; a name no role nor column has is the user's
/// error, on the UiNode filtered by it.
#[test]
fn a_filter_reads_a_table_spawner_s_columns() {
    // A rule spawning nothing: a spawner takes no filter.
    const PUSH: SceneId = SceneId::from_raw(15);
    let rules = rules_with(PUSH, PUSH_RULE);
    let mut ui_graph = graph_of_words(vec![
        table_spawner(),
        StoredKind::Rule(RuleCall { entry: PUSH }),
        StoredKind::Scene(PlacedScene::new(SPRITES)),
    ]);
    for index in [2, 3] {
        ui_graph.nodes[index].filter.condition = Some("weight > 1.0".to_owned());
    }
    let (scenes, packs) = (scenes(), ParticleScenes::new());
    let (graph, _) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    compile(graph);

    ui_graph.nodes[2].filter.condition = Some("heaviness > 1.0".to_owned());
    let error = scene_interface(parts(&ui_graph, &scenes, &rules, &packs)).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert_eq!(
        error.find_all::<AuthoredId>().last().copied(),
        Some(&ui_graph.nodes[2].id().as_authored())
    );
}

/// A Table spawner creates particles, which a population's rows keep
/// fixed: beside one, the user's error, pointing at both.
#[test]
fn a_table_spawner_beside_a_population_is_refused() {
    let error = interface(&graph_of_words(vec![population(), table_spawner()])).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert!(error.find::<AuthoredId>().is_some());
}

fn table_spawner() -> StoredKind {
    TableUse::Spawner.kind()
}

/// Sets where every newborn starts.
const INIT_POSITION_RULE: &str = r#"
```json5
{outputs: [{role: "init", type: {returns: {role: "position"}}}]}
```
```wgsl
fn init() -> Vector { return Vector(); }
```
"#;

/// An Init rule setting where particles start writes over the Table's
/// column of their position: no conflict, and said, never silent.
#[test]
fn an_init_rule_overrides_the_population_s_column_and_says_so() {
    const SPHERE: SceneId = SceneId::from_raw(14);
    let rules = rules_with(SPHERE, INIT_POSITION_RULE);
    let ui_graph = graph_of_words(vec![
        population(),
        StoredKind::Rule(RuleCall { entry: SPHERE }),
    ]);
    let (scenes, packs) = (scenes(), ParticleScenes::new());
    let parts = parts(&ui_graph, &scenes, &rules, &packs);
    scene_interface(parts).unwrap();
    let overridden = crate::ui_graph::overridden_columns(parts);
    assert_eq!(
        overridden,
        [ColumnOverride {
            ui_node: NodeId::new(0, 2),
            column: SlotId::new("at").unwrap(),
            rule: NodeId::new(0, 3),
        }]
    );
}

/// Sets the velocity of every newborn.
const INIT_VELOCITY_RULE: &str = r#"
```json5
{outputs: [{role: "init", type: {returns: {role: "velocity"}}}]}
```
```wgsl
fn init() -> Vector { return Vector(); }
```
"#;

/// Pushes every particle.
const PUSH_RULE: &str = r#"
```json5
{outputs: [{role: "force"}]}
```
```wgsl
fn force() -> Vector { return Vector(); }
```
"#;

/// `rules()` and the rule of `text`, by `id`.
fn rules_with(id: SceneId, text: &str) -> ParticleRules {
    let mut rules = rules();
    rules.insert(id, Ok(particle_rule(text).into()));
    rules
}

/// The id the system knows the UiNode `AuthoredId::new(0, inner)` of a pack's scene by, inlined
/// by the pack UiNode `AuthoredId::new(0, pack)`.
fn packed(pack: u64, inner: u64) -> UiNodePath {
    UiNodePath::inside(&[AuthoredId::new(0, pack)], AuthoredId::new(0, inner))
}

/// A particle scene placed twice in another inlines its rules twice, each placement under
/// ids of its own, which a relabel keeps; the host takes its rules' minimum rate, and its
/// preview compiles.
#[test]
fn a_pack_s_ids_differ_between_placements_and_stay_across_a_relabel() {
    let rules = rules();
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![StoredKind::Rule(RuleCall { entry: SPRAY })],
    );
    let mut ui_graph = graph(vec![StoredKind::pack(PACK), StoredKind::pack(PACK)]);
    let ids = |ui_graph: &UiGraph| -> Vec<UiNodePath> {
        (ParticleSystemUiNodes::of(parts(ui_graph, &scenes, &rules, &packs)).rules())
            .map(|instance| instance.id.clone())
            .collect()
    };
    let placed = ids(&ui_graph);
    assert_eq!(placed, [packed(1, 1), packed(2, 1)]);
    for node in &mut ui_graph.nodes {
        if let Some(placement) = node.placement_mut() {
            placement.label = format!("{} renamed", placement.label);
        }
    }
    assert_eq!(ids(&ui_graph), placed);
    assert_eq!(
        ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs)).rules_min_rate(),
        Some(FrequencyValue(60.0))
    );
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}

/// A pack placing the scene holding it - here through another pack - is the user's error,
/// on the pack UiNode of the scene compiled.
#[test]
fn a_pack_placing_its_host_is_refused() {
    let rules = rules();
    // The host's scene, as a scene placed in the pack would have it.
    let mut scenes = scenes();
    let host = Arc::new(ParticleScene::new(
        graph(vec![StoredKind::Rule(RuleCall { entry: SPRAY })]),
        disks(),
        scenes.clone(),
        rules.clone(),
        ParticleScenes::new(),
    ));
    let hashes = SceneHashes::of_whole_source(10);
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        SCENE,
        "host",
        hashes,
        host.clone(),
    ));
    let pack = Arc::new(ParticleScene::new(
        UiGraph::of_kinds(PACK, vec![StoredKind::pack(SCENE)]),
        disks(),
        scenes.clone(),
        rules.clone(),
        ParticleScenes::from([(SCENE, host)]),
    ));
    let hashes = SceneHashes::of_whole_source(20);
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        PACK,
        "pack",
        hashes,
        pack.clone(),
    ));
    let packs = ParticleScenes::from([(PACK, pack)]);
    let ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::pack(PACK),
    ]);
    let error = scene_interface(parts(&ui_graph, &scenes, &rules, &packs)).unwrap_err();
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert_eq!(
        error.find_all::<AuthoredId>().last().copied(),
        Some(&AuthoredId::new(0, 2))
    );
}

/// A scene placed in a particle scene that does not load - here a cycle the editor found -
/// is an error on its UiNode, never a UiNode left out: whether it is a pack or a renderer, no
/// one can tell.
#[test]
fn a_scene_that_does_not_load_is_an_error_on_its_ui_node() {
    let mut scenes = scenes();
    scenes.insert_keeping_compiles(Scene::unloadable(
        PACK,
        "pack",
        20,
        user_error!("the scene 'pack' places itself").fix("remove one of the nodes"),
    ));
    let ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::pack(PACK),
    ]);
    let error =
        scene_interface(parts(&ui_graph, &scenes, &rules(), &ParticleScenes::new())).unwrap_err();
    assert_eq!(
        error.find_all::<AuthoredId>().last().copied(),
        Some(&AuthoredId::new(0, 2))
    );
}

/// A pack's pins are a rule's: a toggle per role its rules drive and "include renderers",
/// no output. Turning a role off turns it off on its rules; "include renderers" brings its
/// renderers, never its implicit one: a host with none of its own then draws its default.
#[test]
fn a_pack_s_toggles_reach_its_rules_and_renderers() {
    let rules = rules();
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Scene(PlacedScene::new(SPRITES)),
        ],
    );
    let pins = packs[&PACK].pack_pins().unwrap();
    let ids: Vec<&str> = (pins.inputs.iter())
        .map(|input| input.contract.id.as_str())
        .collect();
    assert_eq!(ids, ["drive_velocity", INCLUDE_RENDERERS]);
    assert!(pins.outputs.is_empty());

    let mut ui_graph = graph(vec![StoredKind::pack(PACK)]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    assert_eq!(system.renderers().count(), 1);
    assert!(system.sources().unwrap().rules[0].undriven.is_empty());

    let off = Value::Bool(BoolValue(false));
    let values = &mut ui_graph.nodes[0].placement_mut().unwrap().values;
    values.insert(drive_toggle_id(ElementRole::Velocity), off.clone());
    values.insert(include_renderers_id(), off);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    assert_eq!(system.renderers().count(), 0);
    assert!(
        system.sources().unwrap().rules[0]
            .undriven
            .contains(&ElementRole::Velocity)
    );
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}

/// What a particle scene's system drives is what its enabled rules and packs drive, less what
/// their toggles turn off.
#[test]
fn a_particle_scene_drives_the_roles_of_its_enabled_rules_and_packs() {
    const SPHERE: SceneId = SceneId::from_raw(14);
    let rules = rules_with(SPHERE, INIT_POSITION_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![StoredKind::Rule(RuleCall { entry: SPRAY })],
    );
    let mut ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPHERE }),
        StoredKind::pack(PACK),
    ]);
    let driven = |ui_graph: &UiGraph| {
        let scene = ParticleScene::new(
            ui_graph.clone(),
            disks(),
            scenes.clone(),
            rules.clone(),
            packs.clone(),
        );
        scene.driven_roles().to_vec()
    };
    assert_eq!(
        driven(&ui_graph),
        [ElementRole::Position, ElementRole::Velocity]
    );
    (ui_graph.nodes[0].placement_mut().unwrap().values).insert(
        drive_toggle_id(ElementRole::Position),
        Value::Bool(BoolValue(false)),
    );
    assert_eq!(driven(&ui_graph), [ElementRole::Velocity]);
    ui_graph.nodes[1].enabled = false;
    assert!(driven(&ui_graph).is_empty());
}

/// A pack's filter applies on top of their own to its rules - but its spawner, which has no
/// particle to test yet - and to the renderers it brings, which then draw a Table of their
/// own; a filter of the host naming the pack names the sources inside it.
#[test]
fn a_pack_counts_as_one_source_and_filters_its_rules_and_renderers() {
    const PUSH: SceneId = SceneId::from_raw(15);
    let rules = rules_with(PUSH, PUSH_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Rule(RuleCall { entry: PUSH }),
            StoredKind::Scene(PlacedScene::new(SPRITES)),
        ],
    );
    let mut ui_graph = graph(vec![
        StoredKind::pack(PACK),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::Rule(RuleCall { entry: PUSH }),
    ]);
    ui_graph.nodes[0].filter.condition = Some("age > 1.0".to_owned());
    ui_graph.nodes[2].filter.sources = vec![NodeId::new(0, 1)];
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let filter_of = |id: &UiNodePath| {
        (system.rules())
            .find(|instance| instance.id == *id)
            .map(|instance| instance.filter.clone())
            .unwrap()
    };
    assert_eq!(
        filter_of(&packed(1, 2)).condition.as_deref(),
        Some("age > 1.0")
    );
    assert_eq!(filter_of(&packed(1, 1)).condition, None, "a spawner");
    assert_eq!(
        filter_of(&UiNodePath::of_ui_node(AuthoredId::new(0, 3))).sources,
        [packed(1, 1)]
    );
    let (_, renderer) = system.renderers().next().unwrap();
    assert_eq!(renderer.filter.condition.as_deref(), Some("age > 1.0"));
    assert_eq!(renderer.drawn_table, Some(0));
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}

/// Two stages of one pack and a rule of the host setting the same attribute conflict between
/// two UiNodes, each named once.
#[test]
fn a_conflict_names_a_pack_once() {
    const INIT_VELOCITY: SceneId = SceneId::from_raw(16);
    let rules = rules_with(INIT_VELOCITY, INIT_VELOCITY_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Rule(RuleCall {
                entry: INIT_VELOCITY,
            }),
        ],
    );
    let ui_graph = graph(vec![
        StoredKind::pack(PACK),
        StoredKind::Rule(RuleCall {
            entry: INIT_VELOCITY,
        }),
    ]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let conflicts =
        HirParticleSystem::conflicts(Dimension::Two, &system.declared_sources()).unwrap();
    let between: Vec<Conflict<NodeId>> = (conflicts.iter())
        .filter_map(|conflict| system.conflict_as_ui_nodes(conflict))
        .collect();
    let Some(Conflict::TwoSets { writers, .. }) = between.first() else {
        panic!("{between:?}");
    };
    let named: Vec<NodeId> = writers.iter().map(|writer| *writer.id()).collect();
    assert_eq!(named.len(), 2, "{named:?}");
    assert!(named.contains(&NodeId::new(0, 1)) && named.contains(&NodeId::new(0, 2)));
}

/// An Init rule in a pack holding a spawner joins the births of that spawner only, never
/// those of the host's spawner.
#[test]
fn an_init_rule_in_a_pack_joins_only_its_pack_s_spawner() {
    const INIT_POSITION: SceneId = SceneId::from_raw(16);
    let rules = rules_with(INIT_POSITION, INIT_POSITION_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Rule(RuleCall {
                entry: INIT_POSITION,
            }),
        ],
    );
    let ui_graph = graph(vec![
        StoredKind::pack(PACK),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
    ]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let plan = HirParticleSystem::plan_of(Dimension::Two, &system.sources().unwrap()).unwrap();
    let joined_by = |spawner: UiNodePath| {
        (plan.births.iter())
            .find(|birth| *birth.source.id() == spawner)
            .map(|birth| birth.init_order.clone())
            .unwrap()
    };
    assert_eq!(joined_by(packed(1, 1)), [packed(1, 2)]);
    assert!(joined_by(UiNodePath::of_ui_node(AuthoredId::new(0, 2))).is_empty());
}

/// An error its system locates on a member - a rule of the scene, a pack's - is located on
/// the UiNode placing it in the scene compiled.
#[test]
fn an_error_on_a_member_is_located_on_the_ui_node_placing_it() {
    let rules = rules();
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![StoredKind::Rule(RuleCall { entry: SPRAY })],
    );
    let ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::pack(PACK),
    ]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let located_at = |id: UiNodePath| {
        let error = system.located(user_error!("a rule's error").attach(id));
        error.find_all::<AuthoredId>().last().copied().copied()
    };
    assert_eq!(
        located_at(UiNodePath::of_ui_node(AuthoredId::new(0, 1))),
        Some(AuthoredId::new(0, 1))
    );
    assert_eq!(located_at(packed(2, 1)), Some(AuthoredId::new(0, 2)));
}

/// Two placements of one pack bring its renderer twice, each a call of the one Sprites
/// specialized for the image it draws, which compile into one system, drawing its particles twice.
#[test]
fn two_placements_of_a_pack_bring_two_renderers() {
    let rules = rules();
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Scene(PlacedScene::new(SPRITES)),
        ],
    );
    let ui_graph = graph(vec![StoredKind::pack(PACK), StoredKind::pack(PACK)]);
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    // A pass drawing one instance per particle, unlike the one compositing the two images.
    let executable = compile(graph);
    let draws_particles = |function: &DataFunction| {
        (function.code.operations.iter()).any(|operation| {
            matches!(operation, Operation::RenderPass(pass) if pass.instance_end.is_some())
        })
    };
    let drawing: Vec<_> = (executable.functions())
        .filter(|(_, function)| draws_particles(function))
        .map(|(id, _)| id)
        .collect();
    let [drawing] = drawing.as_slice() else {
        panic!("one function draws the particles, not {}", drawing.len());
    };
    let draws = (executable.functions())
        .flat_map(|(_, function)| function.code.operations.iter())
        .filter(|operation| matches!(operation, Operation::Call(call) if call.function == *drawing))
        .count();
    assert_eq!(draws, 2);
}

/// Two placements of a pack whose Table spawner a Table scene feeds place that scene twice:
/// two calls of call sites of their own, each located on its pack UiNode, which compile into
/// one system.
#[test]
fn two_placements_of_a_pack_place_the_scene_it_reads_twice() {
    let rules = rules();
    let (scenes, packs) = with_pack_of(scenes(), &rules, graph_of_words(vec![table_spawner()]));
    let ui_graph = graph(vec![StoredKind::pack(PACK), StoredKind::pack(PACK)]);
    let (graph, _) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    let sites: Vec<UiNodePath> = (graph.nodes().iter())
        .filter_map(|node| node.as_any().downcast_ref::<compiler::ir::HirCall>())
        .filter_map(|call| call.call_site.clone())
        // The calls of the renderer drawing the scene, its own, are none of its packs'.
        .filter(|site| !site.enclosing().is_empty())
        .collect();
    let pack_site = |pack| UiNodePath::inside(&[AuthoredId::new(0, pack)], AuthoredId::new(0, 1));
    assert_eq!(sites, [pack_site(1), pack_site(2)]);
    compile(graph);
}

/// A spawner takes no filter, having no particle to test yet, and the editor clears one its
/// UiNode holds - authored while its rule spawned nothing: one left is a bug, the spawner
/// left out with an internal error on its UiNode.
#[test]
fn a_spawner_holding_a_filter_is_an_internal_error() {
    let mut ui_graph = graph(vec![StoredKind::Rule(RuleCall { entry: SPRAY })]);
    ui_graph.nodes[0].filter.condition = Some("age < 1.0".to_owned());
    let (scenes, rules, packs) = (scenes(), rules(), ParticleScenes::new());
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    assert_eq!(system.rules().count(), 0);
    let [error] = system.errors.as_slice() else {
        panic!("one error: {:?}", system.errors);
    };
    assert_eq!(error.kind(), utils::ErrorKind::Internal);
    assert_eq!(
        error.find::<AuthoredId>(),
        Some(&ui_graph.nodes[0].id().as_authored())
    );
}

/// A pack of rules only, holding no source, reaches every particle of its host, as its rules
/// placed in the host would.
#[test]
fn a_pack_with_no_source_reaches_its_host_s_sources() {
    const PUSH: SceneId = SceneId::from_raw(15);
    let rules = rules_with(PUSH, PUSH_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![StoredKind::Rule(RuleCall { entry: PUSH })],
    );
    let ui_graph = graph(vec![
        StoredKind::Rule(RuleCall { entry: SPRAY }),
        StoredKind::pack(PACK),
    ]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let push = (system.rules()).find(|instance| instance.id == packed(2, 1));
    assert!(push.unwrap().filter.lets_every_particle_pass());
}

/// A Force rule in a pack holding a spawner pushes the particles of that spawner only.
#[test]
fn a_force_rule_in_a_pack_reaches_its_pack_s_source_only() {
    const PUSH: SceneId = SceneId::from_raw(15);
    let rules = rules_with(PUSH, PUSH_RULE);
    let (scenes, packs) = with_pack(
        scenes(),
        &rules,
        vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Rule(RuleCall { entry: PUSH }),
        ],
    );
    let ui_graph = graph(vec![
        StoredKind::pack(PACK),
        StoredKind::Rule(RuleCall { entry: SPRAY }),
    ]);
    let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
    let push = (system.rules()).find(|instance| instance.id == packed(1, 2));
    assert_eq!(push.unwrap().filter.sources, [packed(1, 1)]);
    let (graph, warnings) =
        build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}

const ATTRACTOR: SceneId = SceneId::from_raw(14);
const DISK: SceneId = SceneId::from_raw(15);

/// A force toward the edge of a shape it reads, a function input.
const ATTRACTOR_RULE: &str = r#"
```json5
{
    inputs: [{id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, default: "coollab::Disk"}],
    outputs: [{role: "force", type: {parameters: [{role: "position"}]}}],
}
```

```wgsl
fn force(position: Vector) -> Vector {
    var pull = Vector();
    pull.x = -shape(position.xy);
    return pull;
}
```
"#;

const DISK_BRICK: &str = r#"
```json5
{
    inputs: [{id: "radius", type: "Number", default: 0.5}],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

/// A rule's function input nothing is wired into places the scene its rule's entry resolved its
/// default to, as a UiNode it owns, as a Brick placed as a scene does; a project holding no copy
/// of it is told so.
#[test]
fn an_unwired_function_input_of_a_rule_places_its_default() {
    let brick_scene = |id: SceneId, name: &str, text: &str| {
        let source = BrickText::new(text.to_owned()).with_modules(SharedModuleResolver::none());
        Scene::from_source(id, name, SceneHashes::of_whole_source(0), source)
    };
    let mut rules = rules();
    rules.insert(ATTRACTOR, Ok(particle_rule(ATTRACTOR_RULE).into()));
    let built = |scenes: &Scenes| {
        let ui_graph = graph(vec![
            StoredKind::Rule(RuleCall { entry: SPRAY }),
            StoredKind::Rule(RuleCall { entry: ATTRACTOR }),
        ]);
        build_particle_preview_graph(parts(&ui_graph, scenes, &rules, &ParticleScenes::new()))
    };

    let mut scenes = scenes();
    scenes.insert_keeping_compiles(brick_scene(ATTRACTOR, "Attractor", ATTRACTOR_RULE));
    assert!(built(&scenes).is_err());

    scenes.insert_keeping_compiles(brick_scene(DISK, "Disk", DISK_BRICK));
    let defaults = BTreeMap::from([("coollab::Disk".parse().unwrap(), DISK)]);
    scenes.insert_keeping_compiles(
        brick_scene(ATTRACTOR, "Attractor", ATTRACTOR_RULE).with_owned_entry_copies(defaults),
    );
    let (graph, warnings) = built(&scenes).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    compile(graph);
}
