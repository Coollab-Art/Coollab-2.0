//! The particle scene: its rules, its population, its implicit renderer, its
//! rules' filters, its packs and the shape of its particles, placed in a graph
//! scene.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{Project, shipped_brick, shipped_brick_in};
use crate::test_definition::Authored;
use compiler::particles::{Dimension, ParticleShape};
use coollab_formats::ui_graph::{
    UiConnection, UiGraph, UiNode, UiNodeIndex, declared_node_tables, place_owned_defaults,
};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRules, ParticleScene,
    ParticleSceneSettings, ParticleScenes, PlacedScene, TableUse, UiNodeKind, shipped_modules,
};
use coollab_scenes::SceneCopySource;
use runtime::{AuthoredTables, NodeId, TableId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, LengthValue, PercentageValue, Value};
use slots::{LibraryEntryId, SlotId, SlotPath, SlotType};
use std::collections::BTreeMap;
use std::path::Path;

coollab_tests!(
    coloured_by_source,
    ellipses,
    faded_by_opacity_over_life,
    faded_over_life,
    falling_words,
    gravity_on_one_source,
    pack_colours_its_own,
    pack_with_its_renderers,
    pack_without_its_renderers,
    recoloured_when_old,
    rectangles,
    sized_over_life_by_keyframes,
    sprites_drawing_a_checkerboard,
    sprites_drawing_a_star,
    squares_by_default,
    two_filtered_renderers
);

/// The scenes of [`TableParticles`]: the graph scene showing the particle scene, the Table its
/// particles are the rows of, and the built-in Sprites.
const ROOT: SceneId = SceneId::from_raw(0);
pub(super) const PARTICLES: SceneId = SceneId::from_raw(1);
const SIZES: SceneId = SceneId::from_raw(2);
pub(super) const SPRITES: SceneId = SceneId::from_raw(3);

/// A particle scene whose particles are the rows of a Table beside a test - its `position` and
/// `size` columns playing their roles, as `sizes.csv` in `ellipses` - placed in a graph scene
/// showing its image. Its first two UiNodes place the Table and Particles from Table.
pub(super) struct TableParticles {
    pub shape: ParticleShape,
    /// Its UiNodes after the first two.
    pub nodes: Vec<UiNode>,
    /// Its wires besides the Table's into Particles from Table.
    pub connections: Vec<UiConnection>,
    /// The scenes its UiNodes place besides the Table and the built-in Sprites ([`SPRITES`]).
    pub scenes: Scenes,
    /// What its UiNodes' unwired inputs hold.
    pub values: Vec<(ValueKey, Value)>,
}

impl TableParticles {
    /// The project, its Table the file `csv` of the folder of the test `test`, of this group.
    pub(super) fn project(self, test: &str, csv: &str) -> Result<Project> {
        let TableParticles {
            shape,
            nodes,
            connections,
            mut scenes,
            values,
        } = self;
        let ui_node =
            |counter, label: &str, kind| UiNode::new(NodeId::new(0, counter), label, kind);
        let particles = UiGraph {
            scene: PARTICLES,
            nodes: [
                ui_node(1, "sizes", UiNodeKind::Scene(PlacedScene::new(SIZES))),
                ui_node(2, "particles from table", TableUse::Population.kind()),
            ]
            .into_iter()
            .chain(nodes)
            .collect(),
            connections: [UiConnection::new(
                UiNodeIndex(0),
                "table",
                UiNodeIndex(1),
                GRAPH_UI_NODE_PIN,
            )?]
            .into_iter()
            .chain(connections)
            .collect(),
        };
        let table = SceneCopySource::read(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/coollab_tests/particles")
                .join(test)
                .join(csv),
        )?;
        let hashes = SceneHashes::of_whole_source(table.version_hash());
        scenes.insert_keeping_compiles(Scene::from_source(
            SIZES,
            "sizes",
            hashes,
            table.with_modules(shipped_modules()),
        ));
        let drawn_by_default = add_sprite_defaults(&mut scenes)?;
        scenes.insert_keeping_compiles(sprites(SPRITES, &drawn_by_default)?);
        let particles = ParticleScene::new(
            particles,
            ParticleSceneSettings {
                dimension: Dimension::Two,
                shape,
            },
            scenes.clone(),
            ParticleRules::new(),
            ParticleScenes::new(),
        )
        .drawing_by_default_with(drawn_by_default);
        scenes.insert_keeping_compiles(Scene::from_source(
            PARTICLES,
            "particles",
            SceneHashes::of_whole_source(0),
            particles,
        ));
        let root = UiGraph {
            scene: ROOT,
            nodes: vec![
                ui_node(
                    100,
                    "particles",
                    UiNodeKind::Scene(PlacedScene::new(PARTICLES)),
                ),
                ui_node(
                    101,
                    "image",
                    UiNodeKind::Output(OutputDeclaration {
                        id: SlotId::new("image")?,
                        label: "image".to_owned(),
                        slot_type: SlotType::RADIANCE_IMAGE,
                        archetype_part: None,
                    }),
                ),
            ],
            connections: vec![UiConnection::new(
                UiNodeIndex(0),
                "image",
                UiNodeIndex(1),
                GRAPH_UI_NODE_PIN,
            )?],
        };
        Ok(Project {
            graph: root,
            shown: UiNodeIndex(1),
            scenes,
            authored: Authored {
                values,
                tables: Default::default(),
            },
        })
    }
}

/// What the editor's document holds of `particles` that a graph built without one lacks, against
/// `scenes`: its UiNodes' defaults placed into their inputs, as UiNodes they own, and the table
/// each holds as placed, into `tables`.
pub(super) fn as_the_document_holds(
    particles: &mut UiGraph,
    scenes: &Scenes,
    tables: &mut AuthoredTables,
) -> Result<()> {
    place_owned_defaults(particles, scenes)?;
    for (node, slot, table) in declared_node_tables(particles, scenes)? {
        let id = TableId::of_unwired_input(particles.scene, node, &slot);
        tables.set(id, table.cells()?);
    }
    Ok(())
}

// The copies of the shipped Soft Shape and Particle Shape a Sprites draws by default.
const DEFAULT_SOFT_SHAPE: SceneId = SceneId::from_raw(52);
const DEFAULT_PARTICLE_SHAPE: SceneId = SceneId::from_raw(53);

/// Adds to `scenes` the copies of what a Sprites draws by default, a Soft Shape of a Particle
/// Shape, as a project copies them along with it, answering the scene each entry its default
/// names resolves to: a Sprites' ([`sprites`]), and a particle scene's implicit renderer's
/// (`ParticleScene::drawing_by_default_with`).
pub(super) fn add_sprite_defaults(
    scenes: &mut Scenes,
) -> Result<BTreeMap<LibraryEntryId, SceneId>> {
    scenes.insert_keeping_compiles(shipped_brick(DEFAULT_SOFT_SHAPE, "Soft Shape")?);
    scenes.insert_keeping_compiles(shipped_brick_in(
        DEFAULT_PARTICLE_SHAPE,
        "Particles",
        "Particle Shape",
    )?);
    Ok(BTreeMap::from([
        ("coollab::Soft Shape".parse()?, DEFAULT_SOFT_SHAPE),
        ("coollab::Particle Shape".parse()?, DEFAULT_PARTICLE_SHAPE),
    ]))
}

/// The built-in Sprites as the scene `id`, the entries its default sprite names resolving as
/// `drawn_by_default` says ([`add_sprite_defaults`]).
pub(super) fn sprites(
    id: SceneId,
    drawn_by_default: &BTreeMap<LibraryEntryId, SceneId>,
) -> Result<Scene> {
    let source = SceneCopySource::BuiltIn(BuiltInSource {
        id: "particles.sprites".to_owned(),
    });
    let hashes = SceneHashes::of_whole_source(source.version_hash());
    let scene = Scene::from_source(
        id,
        "Sprites",
        hashes,
        source.with_modules(shipped_modules()),
    );
    Ok(scene.resolving_defaults_to(drawn_by_default.clone()))
}

// The shipped Disk and Soft Shape, which `SoftDisk` places.
const DISK: SceneId = SceneId::from_raw(50);
const SOFT_SHAPE: SceneId = SceneId::from_raw(51);

/// What a particle scene's Sprites draw by default, a Disk filling the sprite, softened inside it,
/// but placed by hand, at a hardness of its own: the shipped Disk, of radius 1, wired into a
/// Soft Shape, `align: inside`, which a test wires into a Sprites' `sprite`.
pub(super) struct SoftDisk {
    /// The Disk and the Soft Shape, to append to the particle scene's UiNodes.
    pub nodes: [UiNode; 2],
    /// The values their unwired inputs hold.
    pub values: Vec<(ValueKey, Value)>,
}

impl SoftDisk {
    /// Placed in the particle scene `scene` by UiNodes of the counters `counters`, softened by
    /// `hardness`.
    pub(super) fn new(scene: SceneId, counters: [u64; 2], hardness: f64) -> Result<Self> {
        let [disk, soft_shape] = counters.map(|counter| NodeId::new(0, counter));
        let pin_key = |node, input: &str| -> Result<ValueKey> {
            Ok(ValueKey::UnwiredNodeInput {
                scene,
                node,
                slot: SlotPath::of_slot(SlotId::new(input)?),
            })
        };
        let inside = EnumValue::from_option(&EnumOption {
            as_int: 1,
            as_string: "inside".to_owned(),
        });
        Ok(Self {
            nodes: [
                UiNode::new(disk, "disk", UiNodeKind::Scene(PlacedScene::new(DISK))),
                UiNode::new(
                    soft_shape,
                    "soft shape",
                    UiNodeKind::Scene(PlacedScene::new(SOFT_SHAPE)),
                ),
            ],
            values: vec![
                (pin_key(disk, "radius")?, Value::Length(LengthValue(1.0))),
                (
                    pin_key(soft_shape, "hardness")?,
                    Value::Percentage(PercentageValue(hardness)),
                ),
                (pin_key(soft_shape, "align")?, Value::Enum(inside)),
            ],
        })
    }

    /// The wires from the Disk, at `disk`, into the Soft Shape, at `disk + 1`, and from the Soft
    /// Shape into the `sprite` of the Sprites at `sprites`.
    pub(super) fn wires(disk: usize, sprites: usize) -> Result<[UiConnection; 2]> {
        Ok([
            UiConnection::new(UiNodeIndex(disk), "main", UiNodeIndex(disk + 1), "shape")?,
            UiConnection::new(
                UiNodeIndex(disk + 1),
                "main",
                UiNodeIndex(sprites),
                "sprite",
            )?,
        ])
    }

    /// Adds the shipped Disk and Soft Shape to `scenes`, as a project copies them.
    pub(super) fn add_scenes(scenes: &mut Scenes) -> Result<()> {
        for (id, name) in [(DISK, "Disk"), (SOFT_SHAPE, "Soft Shape")] {
            scenes.insert_keeping_compiles(shipped_brick(id, name)?);
        }
        Ok(())
    }
}
