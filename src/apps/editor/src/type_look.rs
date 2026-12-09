//! How a type is drawn: its pins' shape and dots by its form, and the
//! colour of each family of types, which a pin and a UiNode's header take:
//! one hue per family, told apart under colour blindness, each fitted to the
//! theme's background. Chosen by search, with the check the test below runs.
//! Images are blue as in Coollab 1, Shapes green as in Coollab 1, Math the
//! neutral grey of what drives them - a greyscale image's included -
//! Particles and Tables kin as amber and yellow. A new family's colour that
//! cannot pass the tests makes room by shifting the others slightly, or
//! changing one completely as a last resort: no family's colour is fixed
//! (`339-Shapes Tab and Type Colours.md`).

use crate::document::UiNode;
use crate::theme::Theme;
use coollab_scenes::MainTab;
use egui::Color32;
use egui_noodle::{PinLook, PinShape};
use slots::{Form, OutputContent, Side, SlotId, SlotPath, SlotType};

/// What a type carries for the user, whatever its form: a colour, a shape's distance, a number...
/// The nodes menu's main tabs are close to it, but file an entry by where a user looks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::EnumIter)]
pub enum Family {
    /// A colour, single or an image of it.
    Images,
    /// A shape's distances, single or a function of a position.
    Shapes,
    /// Text, rich text, a path, an option of a list.
    Text,
    /// Every other value, single or a function: numbers, vectors, time, Bool; a greyscale image,
    /// a function of a position to a number.
    Math,
    Events,
    Tables,
    /// What contributes to a particle system: no type, but a family of
    /// UiNodes.
    Particles,
    /// A generic pin no type is bound to yet: white, which holds every
    /// colour, outlined in the light theme by the pins' stroke.
    Unbound,
}

impl Family {
    /// The family of the ValueType `slot_type` carries, whatever its form; a Table's.
    pub fn of(slot_type: &SlotType) -> Family {
        let Some(leaf) = slot_type.as_leaf() else {
            return Family::Tables;
        };
        Family::of_tab(MainTab::of(&SlotType::single(*leaf.value_type())))
    }

    /// The family a main tab's entries are coloured by in the nodes menu.
    pub fn of_tab(tab: MainTab) -> Family {
        match tab {
            MainTab::Images => Family::Images,
            MainTab::Shapes => Family::Shapes,
            MainTab::Text => Family::Text,
            MainTab::Math => Family::Math,
            MainTab::Events => Family::Events,
            MainTab::Tables => Family::Tables,
            MainTab::Particles => Family::Particles,
            // UiNodes of every type: no family of their own.
            MainTab::InputsAndOutputs => Family::Unbound,
        }
    }

    pub fn color(self, theme: Theme) -> Color32 {
        match (self, theme) {
            (Family::Images, Theme::Dark) => Color32::from_rgb(0x41, 0x73, 0xd3),
            (Family::Images, Theme::Light) => Color32::from_rgb(0x2a, 0x4e, 0xba),
            (Family::Shapes, Theme::Dark) => Color32::from_rgb(0x88, 0xd0, 0x9c),
            (Family::Shapes, Theme::Light) => Color32::from_rgb(0x48, 0x80, 0x68),
            (Family::Text, Theme::Dark) => Color32::from_rgb(0xd3, 0xa4, 0xe8),
            (Family::Text, Theme::Light) => Color32::from_rgb(0x43, 0x15, 0x55),
            (Family::Math, Theme::Dark) => Color32::from_rgb(0x94, 0x94, 0x94),
            (Family::Math, Theme::Light) => Color32::from_rgb(0x59, 0x59, 0x59),
            (Family::Events, Theme::Dark) => Color32::from_rgb(0xe0, 0x4c, 0x3b),
            (Family::Events, Theme::Light) => Color32::from_rgb(0x6e, 0x1f, 0x16),
            (Family::Tables, Theme::Dark) => Color32::from_rgb(0xf0, 0xda, 0x4f),
            (Family::Tables, Theme::Light) => Color32::from_rgb(0x8a, 0x72, 0x1e),
            (Family::Particles, Theme::Dark) => Color32::from_rgb(0xe7, 0x98, 0x25),
            (Family::Particles, Theme::Light) => Color32::from_rgb(0x7b, 0x52, 0x1d),
            (Family::Unbound, Theme::Dark | Theme::Light) => Color32::WHITE,
        }
    }

    /// The family a placed UiNode takes the colour of: the Particles' for what
    /// contributes to a particle system, else what it gives (its main output),
    /// else what it takes (its main input); `Unbound` while it is generic and
    /// nothing binds it.
    pub fn of_node(node: &UiNode) -> Family {
        if node.particle_role().is_system_part() {
            return Family::Particles;
        }
        let Some(interface) = node.interface() else {
            return Family::Unbound;
        };
        // Each with whether what gives it its type - a generic input, a generic parameter - is
        // bound: until then, it is only known as its declared bound.
        let bound_types = node.bound_types();
        let is_bound = |input: &SlotId| bound_types.type_of(input).is_some();
        let main = (interface.main_outputs().first())
            .map(|output| {
                let contract = &output.contract;
                let bound = match &contract.content {
                    OutputContent::SameAs(same_as) => is_bound(&same_as.input),
                    OutputContent::ColumnsAdded(added) => is_bound(&added.base.input),
                    OutputContent::Leaf(_) | OutputContent::Bundle(_) => {
                        (contract.generic.as_ref())
                            .is_none_or(|generic| bound_types.parameter(&generic.name).is_some())
                    }
                };
                (Side::Output, &contract.id, bound)
            })
            .or_else(|| {
                (interface.main_inputs().first()).map(|input| {
                    let id = &input.contract.id;
                    (
                        Side::Input,
                        id,
                        !input.contract.is_generic() || is_bound(id),
                    )
                })
            });
        let Some((side, id, bound)) = main else {
            return Family::Unbound;
        };
        if !bound {
            return Family::Unbound;
        }
        (node.pin_type_at(side, &SlotPath::of_slot(id.clone())))
            .map_or(Family::Unbound, |pin_type| Family::of(&pin_type))
    }
}

/// The colour of `node`'s header: its family's, or black, as in Coollab 1,
/// while what it places is gone or does not load - apart from every family.
pub fn header_color(node: &UiNode, theme: Theme) -> Color32 {
    match node.interface() {
        Some(_) => Family::of_node(node).color(theme),
        None => Color32::BLACK,
    }
}

/// How a pin of `slot_type` is drawn: its family's colour, its dots and its
/// shape.
pub fn pin_look(slot_type: &SlotType, theme: Theme) -> PinLook {
    PinLook {
        color: Family::of(slot_type).color(theme),
        dots: pin_dots(slot_type),
        shape: pin_shape(slot_type),
    }
}

/// How a pin of `slot_type` is drawn, by its form: a single value a circle,
/// a function of a position (an image, a volume) a square, any other
/// function (a curve, a blend) a diamond, a List or a Table - N rows - a
/// stack.
fn pin_shape(slot_type: &SlotType) -> PinShape {
    let leaf = match slot_type {
        SlotType::Bundle { .. } if slot_type.is_table() => return PinShape::Stack,
        SlotType::Bundle { .. } => return PinShape::Circle,
        SlotType::Leaf(leaf) => leaf,
    };
    match leaf.form() {
        Form::Value => PinShape::Circle,
        Form::List => PinShape::Stack,
        form if form.is_function_of_a_position_2d() || form.is_function_of_a_position_3d() => {
            PinShape::Square
        }
        Form::Function { .. } => PinShape::Diamond,
    }
}

/// How many dots a pin of `slot_type` shows: the dimension of a single
/// value of 1, 2 or 3 numbers, 0 for anything else.
fn pin_dots(slot_type: &SlotType) -> u8 {
    // TODO(Editor) the four-component and matrix ValueTypes show no dimension
    // yet: rare on a user's graph.
    (slot_type.single_value_type())
        .and_then(|value_type| value_type.component_count())
        .filter(|count| *count <= 3)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{AuthoredSceneSpec, AuthoredUiNode, Document, UiNodeKind, imagined_node};
    use coollab_formats::PlacedScene;
    use egui::ecolor;
    use runtime::SceneId;
    use slots::{Form, LeafType, Member, Parameter, Parameters, SlotId, Table, ValueType};
    use strum::IntoEnumIterator;
    use utils::Clamped;

    /// Machado, Oliveira & Fernandes (2009) at severity 1, on linear RGB.
    const PROTAN: [[f64; 3]; 3] = [
        [0.152286, 1.052583, -0.204868],
        [0.114503, 0.786281, 0.099216],
        [-0.003882, -0.048116, 1.051998],
    ];
    const DEUTAN: [[f64; 3]; 3] = [
        [0.367322, 0.860646, -0.227968],
        [0.280085, 0.672501, 0.047413],
        [-0.011820, 0.042940, 0.968881],
    ];
    const TRITAN: [[f64; 3]; 3] = [
        [1.255528, -0.076749, -0.178779],
        [-0.078411, 0.930809, 0.147602],
        [0.004733, 0.691367, 0.303900],
    ];
    const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn relative_luminance(color: Color32) -> f64 {
        let [r, g, b] = linear_rgb(color);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast_ratio(a: f64, b: f64) -> f64 {
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn linear_rgb(color: Color32) -> [f64; 3] {
        let channel = |value: u8| f64::from(ecolor::linear_f32_from_gamma_u8(value));
        [channel(color.r()), channel(color.g()), channel(color.b())]
    }

    fn seen(color: Color32, vision: &[[f64; 3]; 3]) -> [f64; 3] {
        let rgb = linear_rgb(color);
        vision.map(|row| (row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2]).clamped(0.0, 1.0))
    }

    fn oklab([r, g, b]: [f64; 3]) -> [f64; 3] {
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ]
    }

    /// OKLab distance, x100.
    fn distance(a: Color32, b: Color32, vision: &[[f64; 3]; 3]) -> f64 {
        let [a, b] = [oklab(seen(a, vision)), oklab(seen(b, vision))];
        100.0 * ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    /// Any two families stay apart for normal vision and under each kind of
    /// colour blindness: a pin of one is never mistaken for one of the
    /// other.
    #[test]
    fn every_pair_of_families_stays_apart_under_colour_blindness() {
        const MIN_DISTANCE: f64 = 8.0;
        for theme in [Theme::Dark, Theme::Light] {
            let families: Vec<Family> = Family::iter().collect();
            for (index, a) in families.iter().enumerate() {
                for b in &families[index + 1..] {
                    for vision in [IDENTITY, PROTAN, DEUTAN, TRITAN] {
                        let apart = distance(a.color(theme), b.color(theme), &vision);
                        assert!(
                            apart >= MIN_DISTANCE,
                            "{a:?} and {b:?} in {theme:?}: {apart:.1}"
                        );
                    }
                }
            }
        }
    }

    /// A pin stands out of its theme's canvas and of a UiNode's body, whose
    /// edge it sits on - but the light theme's white, which its outline
    /// makes stand out (`node_graph::canvas_style`).
    #[test]
    fn every_family_contrasts_with_what_its_pins_sit_on() {
        for theme in [Theme::Dark, Theme::Light] {
            let palette = theme.palette();
            for surface in [palette.background, palette.medium] {
                for family in Family::iter() {
                    if (family, theme) == (Family::Unbound, Theme::Light) {
                        continue;
                    }
                    let ratio = contrast_ratio(
                        relative_luminance(family.color(theme)),
                        relative_luminance(surface),
                    );
                    assert!(ratio >= 3.0, "{family:?} in {theme:?}: {ratio:.2}");
                }
            }
        }
    }

    /// A UiNode placing a scene the project doesn't hold is black, whatever
    /// the theme.
    #[test]
    fn a_ui_node_whose_scene_is_gone_is_black() {
        let document = Document::new();
        let kind = UiNodeKind::Scene(PlacedScene::new(SceneId::from_raw(1)));
        let node = UiNode::new(
            document.entries(),
            AuthoredUiNode::placing(kind),
            imagined_node(),
            AuthoredSceneSpec::Graph,
        );
        assert_eq!(header_color(&node, Theme::Dark), Color32::BLACK);
        assert_eq!(header_color(&node, Theme::Light), Color32::BLACK);
    }

    #[test]
    fn a_type_s_family_is_what_it_is_for() {
        let single = |value_type| SlotType::Leaf(LeafType::single(value_type));
        let image = SlotType::Leaf(LeafType::function_of_a_position_2d(ValueType::Number));
        assert_eq!(Family::of(&image), Family::Math);
        assert_eq!(
            Family::of(&SlotType::function_of_a_position_2d(ValueType::Color)),
            Family::Images
        );
        assert_eq!(
            Family::of(&SlotType::function_of_a_position_2d(
                ValueType::SignedDistance
            )),
            Family::Shapes
        );
        assert_eq!(
            Family::of(&single(ValueType::SignedDistance)),
            Family::Shapes
        );
        assert_eq!(Family::of(&single(ValueType::Color)), Family::Images);
        assert_eq!(Family::of(&single(ValueType::Duration)), Family::Math);
        assert_eq!(Family::of(&single(ValueType::Bool)), Family::Math);
        assert_eq!(Family::of(&single(ValueType::Event)), Family::Events);
        assert_eq!(pin_dots(&single(ValueType::Position2D)), 2);
        assert_eq!(pin_dots(&image), 0);
    }

    #[test]
    fn a_pin_is_drawn_for_its_form() {
        assert_eq!(
            pin_shape(&SlotType::Leaf(LeafType::single(ValueType::Number))),
            PinShape::Circle
        );
        assert_eq!(
            pin_shape(&SlotType::Leaf(LeafType::function_of_a_position_2d(
                ValueType::Color
            ))),
            PinShape::Square
        );
        assert_eq!(
            pin_shape(&SlotType::column_of(ValueType::Number)),
            PinShape::Stack
        );
        let curve = Form::Function {
            parameters: Parameters::new(vec![Parameter {
                id: "t".into(),
                value_type: ValueType::Number,
            }])
            .unwrap(),
        };
        let curve = LeafType::single(ValueType::Position2D).in_form(curve);
        assert_eq!(pin_shape(&SlotType::Leaf(curve)), PinShape::Diamond);
        let table = Table::new(
            vec![Member {
                id: SlotId::new("x").unwrap(),
                slot_type: SlotType::column_of(ValueType::Number),
                role: None,
            }],
            vec![],
        )
        .unwrap();
        assert_eq!(pin_shape(&table.slot_type()), PinShape::Stack);
    }
}
