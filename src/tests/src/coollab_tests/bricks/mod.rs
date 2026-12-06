//! Bricks, the WGSL scene files: each called like any scene, the code of the functions wired into
//! it spliced into its own, what it returns into the shader of what reads it, a shape drawn where a
//! colour is read, baked where stored data is. A function
//! wired where a Brick reads one value is lifted, or read by the domain rule.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::Project;
use crate::coollab_tests::shipped_brick;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, LengthValue, Position2DValue, Value};
use slots::{LeafType, SlotId, SlotPath, SlotType};

coollab_tests!(
    checkerboard_into_isf_lod_blur,
    colors_mixed_toward_transparent,
    disk_into_isf {
        test_by_macro,
        test_by_texture2d
    },
    disk_into_isf_by_texel_fetch,
    gradient_mapped_distances,
    isf_read_by_a_brick,
    mixed_the_short_way,
    noise_radius_disk,
    outline_aligned,
    ring_of_diamonds,
    rotated_twice,
    screen_of_two_images,
    sine_of_time_as_radius,
    soft_shape_aligned,
    outlined_disk {
        test_wired,
        test_unwired,
        test_through_a_graph_scene
    }
);

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);
const SCREEN: SceneId = SceneId::from_raw(2);
const ALIGNED: SceneId = SceneId::from_raw(3);

/// Three shipped Disks side by side, each into the shipped Brick `aligned` - one taking a
/// `shape` and an `align` - at each `align`, left to right `centered`, `inside` and `outside`,
/// their values else at `values` (by input) and their defaults; screened into one image by the
/// shipped Screen, white over transparent.
fn three_aligned(aligned: &str, values: &[(&str, Value)]) -> Result<Project> {
    let mut nodes = Vec::new();
    let mut connections = Vec::new();
    let mut authored = Vec::new();
    let aligns = [(0, "centered"), (1, "inside"), (2, "outside")];
    let mut shaped_disks = Vec::new();
    for (index, (as_int, align)) in aligns.into_iter().enumerate() {
        let (disk, shaped) = (nodes.len(), nodes.len() + 1);
        shaped_disks.push(shaped);
        nodes.push(placing(&format!("disk {align}"), DISK));
        nodes.push(placing(&format!("{aligned} {align}"), ALIGNED));
        connections.push(wire(disk, "main", shaped, "shape")?);
        let center = Position2DValue(DVec2::new(0.8 * (index as f64 - 1.0), 0.0));
        authored.push((pin_key(&nodes[disk], "center")?, Value::Position2D(center)));
        authored.push((
            pin_key(&nodes[disk], "radius")?,
            Value::Length(LengthValue(0.3)),
        ));
        let align = EnumValue::from_option(&EnumOption {
            as_int,
            as_string: align.to_owned(),
        });
        authored.push((pin_key(&nodes[shaped], "align")?, Value::Enum(align)));
        for (input, value) in values {
            authored.push((pin_key(&nodes[shaped], input)?, value.clone()));
        }
    }
    // The first two screened, then the third over them.
    let [first, second, third] = shaped_disks[..] else {
        unreachable!("one shaped disk per align")
    };
    let screens = nodes.len();
    nodes.push(placing("screen first two", SCREEN));
    nodes.push(placing("screen the third", SCREEN));
    connections.extend([
        wire(first, "main", screens, "over")?,
        wire(second, "main", screens, "under")?,
        wire(third, "main", screens + 1, "over")?,
        wire(screens, "main", screens + 1, "under")?,
    ]);
    let image = nodes.len();
    nodes.push(image_output()?);
    connections.push(wire(screens + 1, "main", image, GRAPH_UI_NODE_PIN)?);
    let mut scenes = Scenes::new();
    for (id, name) in [(DISK, "Disk"), (SCREEN, "Screen"), (ALIGNED, aligned)] {
        scenes.insert_keeping_compiles(shipped_brick(id, name)?);
    }
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes,
            connections,
        },
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored {
            values: authored,
            tables: Default::default(),
        },
    })
}

/// What the value set on the input `input` of `node`, of the root, left unwired, is kept under.
fn pin_key(node: &UiNode, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: ROOT,
        node: node.id,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    UiNode::new(
        NodeId::new(0, utils::stable_hash(label)),
        label,
        UiNodeKind::Scene(PlacedScene::new(scene)),
    )
}

/// The image Output, of colours.
fn image_output() -> Result<UiNode> {
    let output = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    };
    Ok(UiNode::new(
        NodeId::new(0, utils::stable_hash("image")),
        "image",
        UiNodeKind::Output(output),
    ))
}

/// From the output `output` of the UiNode at `from` into the input `input` of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    UiConnection::new(UiNodeIndex(from), output, UiNodeIndex(to), input)
}
