use super::Route;
use crate::prelude::EnumValue;
use crate::{EnumValueBridge, Form, SlotType, ValueType};
use std::mem::discriminant;
use std::sync::Arc;
use utils::{Result, internal_error, user_error};

/// What a conversion op does to a value's ValueType.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ValueTypeStep {
    /// The single sensible conversion, which the user is never asked about
    /// (`SlotType::is_subtype_of`).
    Subtype,
    /// Into the ValueType a shader stores it as, though it is no subtype (a date
    /// in a `vec4`, an enum in an `int`): inserted by the compiler alone for
    /// a uniform field, never offered on a wire.
    ShaderStorage,
    /// An enum into the position of its label among the labels of its options, its int ignored,
    /// so a value saved before the options were reordered, inserted or removed still selects its
    /// option, and one off them errs: inserted by the code that knows the options, a Rust type's
    /// (`EnumValueBridge::labels`), never offered on a wire. See `86-Enum Value Model.md`.
    EnumPosition(EnumLabels),
    /// An `Integer` into the option at that position among the labels, by its label alone, and
    /// one off them errs: an option picked by a number a graph computes, as the tests drive a
    /// Switcher's selection from the clock. Inserted by the code that knows the options, never
    /// offered on a wire.
    EnumOption(EnumLabels),
    /// Through the plain type of a family both ValueTypes are in, each half as the wire chooses.
    Route(Route),
    /// A `SignedDistance` drawn into its coverage, an opacity - 1 inside, 0 outside, antialiased
    /// over the footprint its consumer evaluates it at (`footprint()`: a pixel) - then read as an
    /// opacity is, into what `is_drawn_into` accepts. Never asked about, as a subtype; only from
    /// a function of a 2D position, which a footprint is the size of an area of: a single distance
    /// takes the route reading its distance ([`Self::between`]). A function's distance is read by
    /// a UiNode saying so (`350-Shapes Read as Numbers.md`).
    Drawn,
}

impl ValueTypeStep {
    /// An enum of `T` into the position of its label among `T`'s variants, erring on any other.
    pub fn enum_position<T: EnumValueBridge>() -> Self {
        let labels = (T::labels().iter()).map(|label| (*label).to_owned());
        ValueTypeStep::EnumPosition(EnumLabels {
            labels: labels.collect(),
        })
    }

    /// The step from a value of `from`, of `form`, to one of another ValueType, `to`, a route at
    /// its defaults; `None` when no step makes sense. In order: a subtype, a `SignedDistance`
    /// function of a 2D position drawn - a single distance, or a function of anything else, reads
    /// its distance by its route -, then the route through a plain type both are held as
    /// ([`Route::between`]). Never `ShaderStorage`, which only the runtime knows.
    pub fn between(from: &ValueType, form: &Form, to: &ValueType) -> Option<ValueTypeStep> {
        if from.is_subtype_of(to) {
            return Some(ValueTypeStep::Subtype);
        }
        // A pixel gives its antialiasing a width: anything else has none.
        if *from == ValueType::SignedDistance && form.is_function_of_a_position_2d() {
            return is_drawn_into(to).then_some(ValueTypeStep::Drawn);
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
            | ValueTypeStep::EnumOption(_)
            | ValueTypeStep::Drawn => None,
        }
    }
}

/// The labels of an enum's options, in order ([`ValueTypeStep::EnumPosition`],
/// [`ValueTypeStep::EnumOption`]).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct EnumLabels {
    pub labels: Arc<[String]>,
}

impl EnumLabels {
    /// The position of `value`'s label among its labels, erring on a value off them.
    pub fn position_of(&self, value: &EnumValue) -> Result<i64> {
        let position = (value.as_str())
            .and_then(|label| self.labels.iter().position(|option| option == label));
        match position {
            Some(position) => Ok(i64::try_from(position)?),
            None => Err(match value.as_str() {
                Some(label) => user_error!("'{label}' is no option of {}", self.labels.join(", "))
                    .fix("pick another option"),
                None => internal_error!(
                    "an option of {} has no label, only the int {:?}",
                    self.labels.join(", "),
                    value.as_int()
                ),
            }),
        }
    }

    /// The option at `position` among its labels, by its label alone, erring off them.
    pub fn option_at(&self, position: i64) -> Result<EnumValue> {
        let label = usize::try_from(position)
            .ok()
            .and_then(|position| self.labels.get(position));
        match label {
            Some(label) => Ok(EnumValue::label_only(label.clone())),
            None => Err(user_error!(
                "{position} is the position of no option of {}",
                self.labels.join(", ")
            )
            .fix(format!(
                "keep it from 0 to {}",
                self.labels.len().saturating_sub(1)
            ))),
        }
    }
}

/// Whether a shape is drawn into `to` ([`ValueTypeStep::Drawn`]): what an `Opacity` reaches by a
/// subtype (a `Number`, white at that alpha a colour), or as the same number read as another
/// ValueType (a `Percentage`, a `Length`: a coverage in [0, 1] needs no fit into its domain) - never
/// rounded into an `Integer`, thresholded into a `Bool` nor read in a unit.
fn is_drawn_into(to: &ValueType) -> bool {
    // Never drawn again: an `Opacity` is no `SignedDistance`.
    match ValueTypeStep::between(&ValueType::Opacity, &Form::Value, to) {
        Some(ValueTypeStep::Subtype) => true,
        Some(ValueTypeStep::Route(route)) => route.keeps_the_numbers(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorToNumber, PlainType, RadianceToColor, ReadIn, ReadOut};

    fn between(from: ValueType, to: ValueType) -> Option<ValueTypeStep> {
        ValueTypeStep::between(&from, &Form::Value, &to)
    }

    /// A shape is drawn into what an opacity reads as keeping its number - a number, a length (a
    /// Disk sizing a Checkerboard), a colour - never read as its distance; not into what an
    /// opacity reaches rounded, thresholded or in a unit. A single distance reads as its distance,
    /// into all of them.
    #[test]
    fn a_shape_is_drawn_into_what_an_opacity_reads_as() {
        let shape = |to| {
            ValueTypeStep::between(
                &ValueType::SignedDistance,
                &Form::FUNCTION_OF_A_POSITION_2D,
                &to,
            )
        };
        let distance =
            |to| between(ValueType::SignedDistance, to).is_some_and(|step| step.route().is_some());
        for to in [
            ValueType::Opacity,
            ValueType::Number,
            ValueType::Percentage,
            ValueType::SignedPercentage,
            ValueType::Length,
            ValueType::Color,
            ValueType::Radiance,
        ] {
            assert_eq!(shape(to), Some(ValueTypeStep::Drawn), "into {to:?}");
            assert!(distance(to), "a single distance into {to:?}");
        }
        for to in [ValueType::Integer, ValueType::Bool, ValueType::Angle] {
            assert_eq!(shape(to), None, "into {to:?}");
            assert!(distance(to), "a single distance into {to:?}");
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
                between(from, to)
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
            between(ValueType::Number, ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            between(ValueType::Color, ValueType::Radiance),
            Some(ValueTypeStep::Subtype)
        );
        assert_eq!(
            between(ValueType::Radiance, ValueType::Color),
            Some(ValueTypeStep::Route(Route {
                through: PlainType::Vector4,
                read_out: ReadOut::AsIs,
                read_in: ReadIn::ShownAsColor(RadianceToColor::Tonemap),
            }))
        );
        assert_eq!(
            between(ValueType::Radiance, ValueType::Number)
                .and_then(|step| step.route())
                .map(|route| route.read_out),
            Some(ReadOut::ColorAsNumber(ColorToNumber::Lightness))
        );
    }
}
