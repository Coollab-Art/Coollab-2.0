//! The chains of library scenes a wire is routed through where no conversion plugs it: a function
//! of a number into a curve through Function to Curve, a curve into a shape through Curve to Shape.
//! Declared chain by chain, never searched, so none hides its choice (`351-One Conversion Plan.md`).

use crate::{
    Carrier, EntryId, Form, LeafType, LibraryEntryId, Offer, PlugEnd, PlugTo, Refusal, SlotType,
    ValueType, ValueTypeStep,
};
use utils::{Error, user_error};

/// A chain of library scenes placed on a wire where nothing else plugs it
/// ([`crate::Plug::Bridged`]): the UiNodes placing them hidden, owned by the wire.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Bridge {
    /// A function of a number into a curve: its graph.
    FunctionToCurve,
    /// A curve into a shape: the curve stroked.
    CurveToShape,
    /// A function of a number into a shape: its graph, stroked.
    FunctionToShape,
}

/// One scene of a [`Bridge`]: the shipped library entry it places, its input playing
/// `modifier.input` and its output `modifier.output`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BridgeStep {
    FunctionToCurve,
    CurveToShape,
}

impl Bridge {
    pub const ALL: [Bridge; 3] = [
        Bridge::FunctionToCurve,
        Bridge::CurveToShape,
        Bridge::FunctionToShape,
    ];

    /// Its scenes, in the order the wire goes through them.
    pub fn steps(self) -> &'static [BridgeStep] {
        match self {
            Bridge::FunctionToCurve => &[BridgeStep::FunctionToCurve],
            Bridge::CurveToShape => &[BridgeStep::CurveToShape],
            Bridge::FunctionToShape => &[BridgeStep::FunctionToCurve, BridgeStep::CurveToShape],
        }
    }

    /// For a user: the scenes it goes through.
    pub fn label(self) -> &'static str {
        match self {
            Bridge::FunctionToCurve => "Function to Curve",
            Bridge::CurveToShape => "Curve to Shape",
            Bridge::FunctionToShape => "Function to Curve, then Curve to Shape",
        }
    }

    /// The user error of a wire from `from` into `to`, an input the user knows as `input`, that
    /// plugs through it, compiled without the UiNodes of its scenes: the project holds no copy of
    /// one, or nothing placed them.
    pub fn unplaced_error(self, from: &SlotType, to: &SlotType, input: &str) -> Error {
        let label = self.label();
        user_error!("a {from} plugs into '{input}', which takes a {to}, only through {label}")
            .fix(format!("insert {label} between them"))
    }
}

impl BridgeStep {
    pub const ALL: [BridgeStep; 2] = [BridgeStep::FunctionToCurve, BridgeStep::CurveToShape];

    /// The name of the entry it places, its id in the package `coollab`.
    pub fn name(self) -> &'static str {
        match self {
            BridgeStep::FunctionToCurve => "Function to Curve",
            BridgeStep::CurveToShape => "Curve to Shape",
        }
    }

    /// The shipped library entry it places.
    pub fn entry(self) -> LibraryEntryId {
        #[expect(clippy::unwrap_used, reason = "both names are valid entry ids")]
        LibraryEntryId::coollab(EntryId::new(self.name()).unwrap())
    }

    /// What its input takes, as its entry declares it.
    pub fn input_type(self) -> LeafType {
        match self {
            BridgeStep::FunctionToCurve => {
                LeafType::of(ValueType::Number, Form::FUNCTION_OF_A_NUMBER)
            }
            BridgeStep::CurveToShape => curve(),
        }
    }

    /// What its output gives, as its entry declares it.
    pub fn output_type(self) -> LeafType {
        match self {
            BridgeStep::FunctionToCurve => curve(),
            BridgeStep::CurveToShape => {
                LeafType::of(ValueType::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D)
            }
        }
    }
}

fn curve() -> LeafType {
    LeafType::of(ValueType::Position2D, Form::FUNCTION_OF_A_PERCENTAGE)
}

/// The bridge routing `from` into `to`, and what its last scene's output takes into `to`: the one
/// of [`Bridge::ALL`] whose first scene takes `from` as it is - a function, of its ValueType or a
/// subtype - and whose last's output goes into `to` as it is or drawn into a colour or an opacity,
/// never converted into another ValueType. At most one routes a pair
/// (`at_most_one_bridge_routes_a_wire`). `plug_directly` is [`crate::plug()`] without bridges.
pub(crate) fn bridge_routing(
    from: PlugEnd<'_>,
    to: PlugTo<'_>,
    plug_directly: impl Fn(PlugEnd<'_>, PlugTo<'_>) -> Result<Offer, Refusal>,
) -> Option<(Bridge, Offer)> {
    bridges_routing(from, to, plug_directly).next()
}

/// Each bridge [`bridge_routing`] could route `from` into `to` through.
fn bridges_routing<'a>(
    from: PlugEnd<'a>,
    to: PlugTo<'a>,
    plug_directly: impl Fn(PlugEnd<'_>, PlugTo<'_>) -> Result<Offer, Refusal> + 'a,
) -> impl Iterator<Item = (Bridge, Offer)> + 'a {
    // A single value would be a constant function: a flat line nobody asked for.
    let is_a_function =
        (from.slot_type.as_leaf()).is_some_and(|from_type| from_type.form().parameters().is_some());
    let plugs_through = move |bridge: Bridge| {
        let steps = bridge.steps();
        let (first, last) = (steps.first()?, steps.last()?);
        let first_input = SlotType::Leaf(first.input_type());
        let into_first = PlugTo {
            end: PlugEnd {
                carrier: Carrier::Code,
                ..PlugEnd::new(&first_input)
            },
            ..PlugTo::new(&first_input)
        };
        let into_first = plug_directly(from, into_first).ok()?;
        if !matches!(
            into_first.value_type_step(),
            None | Some(ValueTypeStep::Subtype)
        ) {
            return None;
        }
        let last_output = SlotType::Leaf(last.output_type());
        let out_of_last = PlugEnd {
            carrier: Carrier::Code,
            ..PlugEnd::new(&last_output)
        };
        let offer = plug_directly(out_of_last, to).ok()?;
        // A shape drawn into a number would be a coverage nobody asked for: a function of a number
        // lifted into a Mix's number makes the Mix a function of it.
        let drawn_into_an_image =
            (offer.target_value_type()).is_some_and(|to| to.is_color() || to == ValueType::Opacity);
        let goes_in = match offer.value_type_step() {
            None | Some(ValueTypeStep::Subtype) => true,
            Some(ValueTypeStep::Drawn) => drawn_into_an_image,
            Some(_) => false,
        };
        goes_in.then_some((bridge, offer))
    };
    (Bridge::ALL.into_iter())
        .filter(move |_| is_a_function)
        .filter_map(plugs_through)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plug, plug, plug_directly};

    fn function_of_a_number(value_type: ValueType) -> SlotType {
        SlotType::Leaf(LeafType::of(value_type, Form::FUNCTION_OF_A_NUMBER))
    }

    fn of_a_position(value_type: ValueType) -> SlotType {
        SlotType::Leaf(LeafType::of(value_type, Form::FUNCTION_OF_A_POSITION_2D))
    }

    fn code(slot_type: &SlotType) -> PlugEnd<'_> {
        PlugEnd {
            carrier: Carrier::Code,
            ..PlugEnd::new(slot_type)
        }
    }

    fn into_code(slot_type: &SlotType) -> PlugTo<'_> {
        PlugTo {
            end: code(slot_type),
            ..PlugTo::new(slot_type)
        }
    }

    /// The bridge `from` plugs into `to` through, if it plugs through one.
    fn bridged(from: &SlotType, to: &SlotType) -> Option<Bridge> {
        match plug(code(from), into_code(to)) {
            Plug::Bridged { bridge, .. } => Some(bridge),
            Plug::Allowed(_) | Plug::Refused(_) => None,
        }
    }

    fn curve_type() -> SlotType {
        SlotType::Leaf(curve())
    }

    fn shape() -> SlotType {
        of_a_position(ValueType::SignedDistance)
    }

    fn image() -> SlotType {
        of_a_position(ValueType::Color)
    }

    #[test]
    fn a_function_of_a_number_bridges_into_a_curve() {
        assert_eq!(
            bridged(&function_of_a_number(ValueType::Number), &curve_type()),
            Some(Bridge::FunctionToCurve)
        );
    }

    #[test]
    fn a_curve_bridges_into_a_shape() {
        assert_eq!(bridged(&curve_type(), &shape()), Some(Bridge::CurveToShape));
    }

    #[test]
    fn a_curve_bridges_into_an_image_drawn() {
        let Plug::Bridged { bridge, offer } = plug(code(&curve_type()), into_code(&image())) else {
            panic!("not bridged");
        };
        assert_eq!(bridge, Bridge::CurveToShape);
        assert_eq!(offer.value_type_step(), Some(ValueTypeStep::Drawn));
    }

    #[test]
    fn a_function_of_a_number_bridges_into_a_shape_and_an_image_through_both() {
        let function = function_of_a_number(ValueType::Number);
        assert_eq!(bridged(&function, &shape()), Some(Bridge::FunctionToShape));
        assert_eq!(bridged(&function, &image()), Some(Bridge::FunctionToShape));
    }

    /// Into a shape read at its reader's point, a function of a number would be lifted, making its
    /// reader a function of that number: it is drawn instead. Into a number, it still is lifted: a
    /// Mix of it is a function of it.
    #[test]
    fn a_function_of_a_number_into_a_shape_is_drawn_rather_than_lifted() {
        let function = function_of_a_number(ValueType::Number);
        let distance = SlotType::single(ValueType::SignedDistance);
        assert_eq!(bridged(&function, &distance), Some(Bridge::FunctionToShape));
        let color = SlotType::single(ValueType::Color);
        assert_eq!(bridged(&function, &color), Some(Bridge::FunctionToShape));
        let number = SlotType::single(ValueType::Number);
        let Plug::Allowed(offer) = plug(code(&function), into_code(&number)) else {
            panic!("not lifted");
        };
        assert_eq!(offer.application(), crate::Application::Lifted);
    }

    #[test]
    fn a_single_value_never_bridges() {
        let number = SlotType::single(ValueType::Number);
        assert_eq!(bridged(&number, &curve_type()), None);
        assert_eq!(bridged(&number, &shape()), None);
    }

    /// What plugs as it is, or converted, never bridges: it keeps its meaning.
    #[test]
    fn what_plugs_without_a_bridge_never_bridges() {
        for (from, to) in [
            (curve_type(), curve_type()),
            (shape(), shape()),
            (shape(), image()),
            (image(), image()),
            (
                function_of_a_number(ValueType::Number),
                function_of_a_number(ValueType::Number),
            ),
        ] {
            assert!(
                matches!(plug(code(&from), into_code(&to)), Plug::Allowed(_)),
                "{from:?} into {to:?}"
            );
        }
    }

    /// No wire has two meanings: at most one bridge routes any pair of types.
    #[test]
    fn at_most_one_bridge_routes_a_wire() {
        let types = [
            function_of_a_number(ValueType::Number),
            function_of_a_number(ValueType::Percentage),
            function_of_a_number(ValueType::Position2D),
            curve_type(),
            shape(),
            image(),
            of_a_position(ValueType::Opacity),
            SlotType::single(ValueType::Number),
        ];
        for from in &types {
            for to in &types {
                let bridges: Vec<_> =
                    bridges_routing(code(from), into_code(to), plug_directly).collect();
                assert!(bridges.len() <= 1, "{from:?} into {to:?}: {bridges:?}");
            }
        }
    }

    /// Each step's output plugs into the next one's input as it is.
    #[test]
    fn each_bridge_s_steps_plug_into_one_another() {
        for bridge in Bridge::ALL {
            for pair in bridge.steps().windows(2) {
                let (output, input) = (
                    SlotType::Leaf(pair[0].output_type()),
                    SlotType::Leaf(pair[1].input_type()),
                );
                let Plug::Allowed(offer) = plug(code(&output), into_code(&input)) else {
                    panic!("{bridge:?}: {pair:?} do not plug");
                };
                assert_eq!(offer.value_type_step(), None, "{bridge:?}");
            }
        }
    }
}
