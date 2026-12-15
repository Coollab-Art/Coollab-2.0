//! The particle scene: its rules, its population, its implicit renderer, its
//! rules' filters, its packs and the shape of its particles, placed in a graph
//! scene.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{Project, add_sprites, shipped_brick};
use crate::test_definition::Authored;
use compiler::particles::{Dimension, ParticleShape};
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{
    ImplicitRenderer, UiConnection, UiGraph, UiNode, UiNodeIndex, place_owned_defaults,
};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRules, ParticleScene, ParticleSceneSettings,
    ParticleScenes, PlacedScene, TableUse, UiNodeKind, shipped_modules,
};
use coollab_scenes::SceneCopySource;
use runtime::AuthoredId;
use runtime::ValueKey;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, LengthValue, PercentageValue, Value};
use slots::{SlotId, SlotPath, SlotType};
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
/// Beside the scenes and the rules of every test, as the one drawing a particle scene placing no
/// renderer ([`particle_scene`]).
pub(super) const SPRITES: SceneId = SceneId::from_raw(54);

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
        let particles = UiGraph::new(
            PARTICLES,
            [
                ui_node(1, "sizes", UiNodeKind::Scene(PlacedScene::new(SIZES))),
                ui_node(2, "particles from table", TableUse::Population.kind()),
            ]
            .into_iter()
            .chain(nodes)
            .collect(),
            [UiConnection::new(
                UiNodeIndex(0),
                "table",
                UiNodeIndex(1),
                GRAPH_UI_NODE_PIN,
            )?]
            .into_iter()
            .chain(connections)
            .collect(),
        );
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
        add_sprites(&mut scenes, SPRITES)?;
        let particles = particle_scene(
            particles,
            ParticleSceneSettings {
                dimension: Dimension::Two,
                shape,
            },
            &scenes,
            ParticleRules::new(),
            ParticleScenes::new(),
        )?;
        scenes.insert_keeping_compiles(Scene::from_source(
            PARTICLES,
            "particles",
            SceneHashes::of_whole_source(0),
            particles,
        ));
        let root = UiGraph::new(
            ROOT,
            vec![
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
            vec![UiConnection::new(
                UiNodeIndex(0),
                "image",
                UiNodeIndex(1),
                GRAPH_UI_NODE_PIN,
            )?],
        );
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

/// The particle scene of `graph`, the scenes of `scenes` placed, as the editor's document holds
/// it: the defaults of its UiNodes placed into their inputs, and while it places no renderer, the
/// Sprites at [`SPRITES`] drawing its particles ([`add_sprites`]). The tables its UiNodes hold as
/// placed are the test's to set ([`super::as_the_document_holds`]).
pub(super) fn particle_scene(
    mut graph: UiGraph,
    settings: ParticleSceneSettings,
    scenes: &Scenes,
    rules: ParticleRules,
    packs: ParticleScenes,
) -> Result<ParticleScene> {
    let implicit = ImplicitRenderer {
        particle_scene: graph.scene,
        renderer: SPRITES,
    };
    place_owned_defaults(&mut graph, scenes, Some(implicit))?;
    Ok(ParticleScene::new(
        graph,
        settings,
        scenes.clone(),
        rules,
        packs,
    ))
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
            Ok(ValueKey::AuthoredValue {
                scene,
                of: node,
                slot: SlotPath::of_slot(SlotId::new(input)?),
            })
        };
        let inside = EnumValue::from_option(&EnumOption {
            as_int: 1,
            as_string: "inside".to_owned(),
            shown_as: None,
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
                (
                    pin_key(AuthoredId::from(disk), "radius")?,
                    Value::Length(LengthValue(1.0)),
                ),
                (
                    pin_key(AuthoredId::from(soft_shape), "hardness")?,
                    Value::Percentage(PercentageValue(hardness)),
                ),
                (
                    pin_key(AuthoredId::from(soft_shape), "align")?,
                    Value::Enum(inside),
                ),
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
