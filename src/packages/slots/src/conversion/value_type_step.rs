use super::{ReadIn, ReadOut, Route};
use crate::{EnumValueBridge, SlotType, ValueType};
use std::mem::discriminant;

/// What a conversion op does to a value's ValueType.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ValueTypeStep {
    /// The single sensible conversion, which the user is never asked about
    /// (`SlotType::is_subtype_of`).
    Subtype,
    /// Into the ValueType a shader stores it as, though it is no subtype (a date
    /// in a `vec4`, an enum in an `int`): inserted by the compiler alone for
    /// a uniform field, never offered on a wire.
    ShaderStorage,
    /// An enum of a Rust type into the position of its label among the type's labels
    /// (`EnumValueBridge::labels`), its int ignored, so a value saved before the options were
    /// reordered still selects its option: inserted by the code that knows the type, never
    /// offered on a wire. Errs on a label that is no option. See `86-Enum Value Model.md`.
    EnumPosition(&'static [&'static str]),
    /// Through the plain type of a family both ValueTypes are in, each half as the wire chooses.
    Route(Route),
    /// A `SignedDistance` drawn into its coverage, an opacity - 1 inside, 0 outside, antialiased
    /// over the footprint its consumer evaluates it at (`footprint()`: a pixel) - then read as an
    /// opacity is, into what `is_drawn_into` accepts. Never asked about, as a subtype; only from
    /// a function of a position, which a footprint is the size of an area of: a single distance
    /// takes the route reading its distance ([`Self::route_between`]). A function's distance is
    /// read by a UiNode saying so (`350-Shapes Read as Numbers.md`).
    Drawn,
}

impl ValueTypeStep {
    /// An enum of `T` into the position of its label among `T`'s variants.
    pub fn enum_position<T: EnumValueBridge>() -> Self {
        ValueTypeStep::EnumPosition(T::labels())
    }

    /// The step from a value of `from` to one of another ValueType, `to`, a route at its
    /// defaults; `None` when no step makes sense. In order: a subtype, a `SignedDistance` drawn,
    /// `Radiance` shown as a `Color`, then the route through a family both are in. Never
    /// `ShaderStorage`, which only the runtime knows. `Drawn` whatever the forms, which only a
    /// function of a position takes (`plug`), and a `SignedDistance` into anything else `None`.
    pub fn between(from: &ValueType, to: &ValueType) -> Option<ValueTypeStep> {
        if from.is_subtype_of(to) {
            return Some(ValueTypeStep::Subtype);
        }
        if *from == ValueType::SignedDistance {
            return is_drawn_into(to).then_some(ValueTypeStep::Drawn);
        }
        Self::route_between(from, to)
    }

    /// The route from `from` to `to` at its defaults, what is no subtype, drawing nothing - a
    /// single `SignedDistance` read as its distance. `Radiance` into a `Color` is read as its
    /// linear channels, then shown.
    pub fn route_between(from: &ValueType, to: &ValueType) -> Option<ValueTypeStep> {
        if (*from, *to) == (ValueType::Radiance, ValueType::Color) {
            return Some(ValueTypeStep::Route(Route {
                family: super::Family::Vector4,
                out: ReadOut::AsIs,
                into: ReadIn::ShownAsColor(super::RadianceToColor::default()),
            }));
        }
        Route::between(*from, *to).map(ValueTypeStep::Route)
    }

    /// The step a single value of `from` takes into `to` that no one is asked about: a subtype's,
    /// both optional or neither. `None` for any other pair - a number read as a length too, which
    /// a number that may be negative reaches through a fit into the length's domain, chosen on its
    /// wire. A wire realizes it as the plan it resolves; a graph built by hand gets it from
    /// `insert_conversions` ([`ResolvedConversion::implicit_between`](super::ResolvedConversion::implicit_between)).
    pub fn implicit_between(from: &SlotType, to: &SlotType) -> Option<ValueTypeStep> {
        (from.single_value_type().is_some()
            && to.single_value_type().is_some()
            && from.is_optional() == to.is_optional()
            && from.is_subtype_of(to))
        .then_some(ValueTypeStep::Subtype)
    }

    /// Whether it is the same step as `other`, whatever each one chooses.
    pub fn is_same_step_as(&self, other: &ValueTypeStep) -> bool {
        match (self, other) {
            (ValueTypeStep::Route(route), ValueTypeStep::Route(other)) => {
                route.is_same_route_as(other)
            }
            (step, other) => discriminant(step) == discriminant(other),
        }
    }

    /// The route it takes, if it is one.
    pub fn route(&self) -> Option<Route> {
        match self {
            ValueTypeStep::Route(route) => Some(*route),
            ValueTypeStep::Subtype
            | ValueTypeStep::ShaderStorage
            | ValueTypeStep::EnumPosition(_)
            | ValueTypeStep::Drawn => None,
        }
    }
}

/// Whether a shape is drawn into `to` ([`ValueTypeStep::Drawn`]): what an `Opacity` reaches by a
/// subtype (a `Number`, white at that alpha a colour), or as the same number read as another
/// ValueType (a `Percentage`, a `Length`: a coverage in [0, 1] needs no fit into its domain) - never
/// rounded into an `Integer`, thresholded into a `Bool` nor read in a unit.
fn is_drawn_into(to: &ValueType) -> bool {
    // Never drawn again: an `Opacity` is no `SignedDistance`.
    match ValueTypeStep::between(&ValueType::Opacity, to) {
        Some(ValueTypeStep::Subtype) => true,
        Some(ValueTypeStep::Route(route)) => route.keeps_the_numbers(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Family, Form, RadianceToColor};

    /// A signed distance is drawn into what an opacity reads as keeping its number - a number, a
    /// length (a Disk sizing a Checkerboard), a colour - never read as its distance; not into what
    /// an opacity reaches rounded, thresholded or in a unit, which a single distance reaches by
    /// its route.
    #[test]
    fn a_signed_distance_is_drawn_into_what_an_opacity_reads_as() {
        for to in [
            ValueType::Opacity,
            ValueType::Number,
            ValueType::Percentage,
            ValueType::SignedPercentage,
            ValueType::Length,
            ValueType::Color,
            ValueType::Radiance,
        ] {
            assert_eq!(
                ValueTypeStep::between(&ValueType::SignedDistance, &to),
                Some(ValueTypeStep::Drawn),
                "into {to:?}"
            );
            assert!(
                (ValueTypeStep::route_between(&ValueType::SignedDistance, &to))
                    .is_some_and(|step| step.route().is_some()),
                "a single distance into {to:?}"
            );
        }
        for to in [ValueType::Integer, ValueType::Bool, ValueType::Angle] {
            assert_eq!(
                ValueTypeStep::between(&ValueType::SignedDistance, &to),
                None,
                "into {to:?}"
            );
            assert!(
                ValueTypeStep::route_between(&ValueType::SignedDistance, &to).is_some(),
                "a single distance into {to:?}"
            );
        }
    }

    /// A number and a length, a vector and a position, read as each other both ways, the same
    /// numbers.
    #[test]
    fn the_same_numbers_read_both_ways() {
        for (from, to) in [
            (ValueType::Number, ValueType::Length),
            (ValueType::Length, ValueType::Number),
            (ValueType::Vector2, ValueType::Position2D),
            (ValueType::Position2D, ValueType::Size2D),
        ] {
            assert!(
                ValueTypeStep::between(&from, &to)
                    .and_then(|step| step.route())
                    .is_some_and(|route| route.keeps_the_numbers()),
                "{from:?} into {to:?}"
            );
        }
    }

    /// Only a subtype of single values is implicit, never losing an optional's absence: a number
    /// read as a length is not, the compiler not knowing whether it may be negative.
    #[test]
    fn only_a_subtype_of_single_values_is_implicit() {
        use crate::LeafType;
        let single = SlotType::single;
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer),
                &single(ValueType::Number)
            ),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::implicit_between(&single(ValueType::Number), &single(ValueType::Length)),
            None
        );
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer).optional(),
                &single(ValueType::Number)
            ),
            None
        );
        assert_eq!(
            ValueTypeStep::implicit_between(
                &single(ValueType::Integer),
                &single(ValueType::Number).optional()
            ),
            None
        );
        let image =
            |value_type| SlotType::Leaf(LeafType::of(value_type, Form::FUNCTION_OF_A_POSITION_2D));
        assert_eq!(
            ValueTypeStep::implicit_between(&image(ValueType::Integer), &image(ValueType::Number)),
            None,
            "an image's is its conversion's"
        );
    }

    /// `Number < Color < Radiance`; `Radiance` reaches a `Color` only
    /// through a reading, the tonemap by default, a clamp on request.
    #[test]
    fn light_into_a_display_colour_is_read_not_a_subtype() {
        assert_eq!(
            ValueTypeStep::between(&ValueType::Number, &ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Color, &ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Radiance, &ValueType::Color),
            Some(ValueTypeStep::Route(Route {
                family: Family::Vector4,
                out: ReadOut::AsIs,
                into: ReadIn::ShownAsColor(RadianceToColor::Tonemap),
            }))
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Radiance, &ValueType::Number)
                .and_then(|step| step.route())
                .map(|route| route.out),
            Some(ReadOut::ColorAsNumber(crate::ColorToNumber::Lightness))
        );
    }
}
