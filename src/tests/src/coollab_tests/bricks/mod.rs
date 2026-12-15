//! Bricks, the WGSL scene files: each called like any scene, the code of the functions wired into
//! it spliced into its own, what it returns into the shader of what reads it, a shape drawn where a
//! colour is read, baked where stored data is. A function wired where a Brick reads one value is
//! lifted, or read by the domain rule; an image wired where it reads a function of something else
//! is lifted too, read at the Brick's point.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{
    Project, add_shipped_brick, copied_scene, image_output_node, shipped_brick, ui_node, wire,
};
use crate::test_definition::Authored;
use compiler::BakeSetting;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, PlacedScene, StoredKind};
use glam::DVec2;
use runtime::AuthoredId;
use runtime::ValueKey;
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, LengthValue, Position2DValue, Value};
use slots::{ClockRole, InheritedRole, SlotId, SlotPath};
use utils::OptionExt;

coollab_tests!(
    angular_gradient,
    checkerboard_into_isf_texture_lod,
    color_ramp_ping_ponged,
    color_ramp_unwired,
    colors_mixed_toward_transparent,
    colour_into_a_function_without_alpha,
    colour_modifiers_chained_across_a_bake,
    combined_color_of_two_noises,
    disk_into_isf {
        test_by_macro,
        test_by_texture2d
    },
    disk_into_isf_by_texel_fetch,
    disk_into_isf_by_texture_gather,
    edges_colored_by_a_mask,
    edges_of_a_checkerboard,
    fractalized_colors,
    fractalized_noise,
    image_into_a_function_of_a_number,
    inverted_image_keeps_its_transparency,
    gradient_mapped_distances,
    isf_read_by_a_brick,
    linear_gradient,
    lissajous_drawn_into_a_shape {
        test_by_hand,
        test_straight
    },
    mixed_the_short_way,
    noise_into_dithering_offset,
    noise_contours_by_an_expression,
    noise_radius_disk,
    normal_of_two_images,
    outline_of_a_picked_graph_scene,
    outline_aligned,
    palette_unwired,
    png_mixed_toward_transparent,
    radial_gradient,
    ramp_into_a_colour_without_alpha,
    ramp_of_an_image_keeps_its_transparency,
    rainbow_multiplied_over_a_gradient,
    rainbow_color_dodged_over_a_gradient,
    rainbow_soft_lit_over_a_gradient,
    rainbow_coloring_a_gradient,
    ring_of_diamonds,
    rotated_twice,
    screen_of_two_images,
    screen_unwired,
    sine_into_a_vertex_shader,
    sine_into_dithering_offset,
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
            shown_as: None,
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
    nodes.push(image_output_node()?);
    connections.push(wire(screens + 1, "main", image, GRAPH_UI_NODE_PIN)?);
    let mut scenes = Scenes::new();
    for (id, name) in [(DISK, "Disk"), (SCREEN, "Screen Blend"), (ALIGNED, aligned)] {
        scenes.insert_keeping_compiles(shipped_brick(id, name)?);
    }
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored {
            values: authored,
            tables: Default::default(),
        },
    })
}

/// The shipped Dithering ISF dithering the shipped Linear Gradient, its Offset wired the `main`
/// of the shipped Brick `offset_brick`, the time wired into its input `timed`, if any.
fn into_dithering_offset(offset_brick: &str, timed: Option<&str>) -> Result<Project> {
    const GRADIENT: SceneId = SceneId::from_raw(1);
    const DITHERING: SceneId = SceneId::from_raw(2);
    const OFFSET: SceneId = SceneId::from_raw(3);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(GRADIENT, "Linear Gradient")?);
    scenes.insert_keeping_compiles(copied_scene(
        DITHERING,
        "../apps/editor/res/Library/Images/Dithering.fs",
    )?);
    scenes.insert_keeping_compiles(shipped_brick(OFFSET, offset_brick)?);
    let (gradient, dithering, offset, image) = (0, 1, 2, 3);
    let mut nodes = vec![
        placing("gradient", GRADIENT),
        placing("dithering", DITHERING),
        placing("offset", OFFSET),
        image_output_node()?,
    ];
    let mut connections = vec![
        wire(gradient, "main", dithering, "input_image")?,
        wire(offset, "main", dithering, "offset")?,
        wire(dithering, "image", image, GRAPH_UI_NODE_PIN)?,
    ];
    if let Some(timed) = timed {
        let time = InheritedInputDeclaration {
            role: InheritedRole::Clock(ClockRole::CurrentTime),
        };
        connections.push(wire(nodes.len(), GRAPH_UI_NODE_PIN, offset, timed)?);
        nodes.push(ui_node("time", StoredKind::InheritedInput(time)));
    }
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored::default(),
    })
}

/// The shipped Bricks `bricks`, placed in order by their names - a name listed twice places the
/// same scene twice -, wired as `wires` wires them (by their indices in `bricks`: from a UiNode's output to
/// another's input), their unwired inputs set as `values` sets them, the last shown through an
/// image Output.
fn shipped_chain(
    bricks: &[&str],
    wires: &[(usize, &str, usize, &str)],
    values: &[(usize, &str, Value)],
) -> Result<Project> {
    let mut names: Vec<&str> = Vec::new();
    let mut nodes = Vec::new();
    for (index, name) in bricks.iter().enumerate() {
        let scene = names
            .iter()
            .position(|known| known == name)
            .unwrap_or_else(|| {
                names.push(name);
                names.len() - 1
            });
        nodes.push(placing(
            &format!("{name} {index}"),
            SceneId::from_raw(scene as u64 + 1),
        ));
    }
    let image = nodes.len();
    nodes.push(image_output_node()?);
    let mut connections = (wires.iter())
        .map(|&(from, output, to, input)| wire(from, output, to, input))
        .collect::<Result<Vec<_>>>()?;
    connections.push(wire(image - 1, "main", image, GRAPH_UI_NODE_PIN)?);
    let values = (values.iter())
        .map(|(node, input, value)| Ok((pin_key(&nodes[*node], input)?, value.clone())))
        .collect::<Result<_>>()?;
    let mut scenes = Scenes::new();
    for (index, name) in names.iter().enumerate() {
        add_shipped_brick(&mut scenes, SceneId::from_raw(index as u64 + 1), name)?;
    }
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// The shipped Palette's rainbow laid over the shipped Radial Gradient by the shipped blend `mode`.
fn rainbow_over_gradient(mode: &str) -> Result<Project> {
    shipped_chain(
        &["Palette", "Radial Gradient", mode],
        &[(0, "main", 2, "over"), (1, "main", 2, "under")],
        &[],
    )
}

/// What the value set on the input `input` of `node`, of the root, left unwired, is kept under.
fn pin_key(node: &UiNode, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::AuthoredValue {
        scene: ROOT,
        of: AuthoredId::from(node.id()),
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    UiNode::new(
        NodeId::new(0, utils::stable_hash(label)),
        label,
        StoredKind::Scene(PlacedScene::new(scene)),
    )
}

/// A shipped colour modifier [`pattern_through`] places.
struct Modifier<'a> {
    /// The shipped Brick, by name.
    brick: &'a str,
    /// The input what comes before it is wired into.
    subject: &'a str,
    /// How its UiNode is read baked.
    bake_setting: BakeSetting,
}

/// The tall test pattern file - spanning the frame's height, transparent on its sides - through the
/// shipped colour modifiers `modifiers` in order, each wired into its input `subject`, the last
/// shown through an image Output.
fn pattern_through(modifiers: &[Modifier]) -> Result<Project> {
    const PATTERN: SceneId = SceneId::from_raw(1);
    // The scene of the `index`-th distinct Brick, after the pattern's.
    let brick_id = |index: usize| SceneId::from_raw(index as u64 + 2);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(
        PATTERN,
        "test-images/test_pattern_vertical.png",
    )?);
    let mut nodes = vec![placing("pattern", PATTERN)];
    let mut connections = Vec::new();
    let mut bricks: Vec<&str> = Vec::new();
    for (index, modifier) in modifiers.iter().enumerate() {
        let brick = match bricks.iter().position(|&known| known == modifier.brick) {
            Some(known) => known,
            None => {
                add_shipped_brick(&mut scenes, brick_id(bricks.len()), modifier.brick)?;
                bricks.push(modifier.brick);
                bricks.len() - 1
            }
        };
        let mut node = placing(&format!("{} {index}", modifier.brick), brick_id(brick));
        (node
            .placement_mut()
            .internal_context("a modifier places no scene")?
            .quality)
            .bake_setting = modifier.bake_setting;
        let output = if index == 0 { "image" } else { "main" };
        connections.push(wire(
            nodes.len() - 1,
            output,
            nodes.len(),
            modifier.subject,
        )?);
        nodes.push(node);
    }
    let image = nodes.len();
    nodes.push(image_output_node()?);
    connections.push(wire(image - 1, "main", image, GRAPH_UI_NODE_PIN)?);
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored::default(),
    })
}
