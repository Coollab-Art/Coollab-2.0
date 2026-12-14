use super::{
    Affine, ColorToNumber, FrequencyUnit, PercentageToNumber, PercentageToPercentage,
    RadianceToColor, Rounding, TimeUnit, TruthThreshold, WireReading,
};
use crate::{AngleUnit, EnumValueBridge, SlotType, ValueType};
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
    /// The same numbers, read as another ValueType: a number read as a percentage of a range
    /// (`Percentage`, `SignedPercentage`) or as an `Opacity`, which a [`Fit`](super::Fit) may bring
    /// into its range, a `Percentage` read as an `Opacity`, or a percentage read as is, which a
    /// reading resolves into ([`WireReading::resolved_step`]).
    Relabel,
    /// A percentage of a range read as a number or as the other percentage, its range mapped onto
    /// another: what a reading remapping it resolves into ([`WireReading::resolved_step`]), never
    /// offered.
    Remap(Affine),
    /// A bare number read as a `Length`, the same value, in its dimension's one unit
    /// (`slots`'s `frame.rs`): 1 is half the image's height in 2D, a meter in 3D. Only a
    /// number into a length, never back, which would forget what it measures. See
    /// `315-Lifting and the Domain Rule.md` and `Length Unit.md`.
    NumberAsLength,
    /// An enum of a Rust type into the position of its label among the type's labels
    /// (`EnumValueBridge::labels`), its int ignored, so a value saved before the options were
    /// reordered still selects its option: inserted by the code that knows the type, never
    /// offered on a wire. Errs on a label that is no option. See `86-Enum Value Model.md`.
    EnumPosition(&'static [&'static str]),
    /// As a wire reads it.
    Reading(WireReading),
    /// A `SignedDistance` drawn into its coverage, an opacity - 1 inside, 0 outside, antialiased
    /// over the footprint its consumer evaluates it at (`footprint()`: a pixel) - then read as an
    /// opacity is, into what `is_drawn_into` accepts. Never asked about, as a subtype; only from
    /// a function of a position, which a footprint is the size of an area of. Its distance is read
    /// by a UiNode saying so (`350-Shapes Read as Numbers.md`).
    Drawn,
}

impl ValueTypeStep {
    /// An enum of `T` into the position of its label among `T`'s variants.
    pub fn enum_position<T: EnumValueBridge>() -> Self {
        ValueTypeStep::EnumPosition(T::labels())
    }

    /// The step from a value of `from` to one of another ValueType, `to`, a
    /// reading at its default; `None` when no step makes sense. A ValueType
    /// reaching an entry through a subtype (`Integer` into `Percentage`,
    /// through `Number`) takes that entry. Never `ShaderStorage`, which only
    /// the runtime knows. `Drawn` whatever the forms, which only a function of a position
    /// may take (`plug`).
    pub fn between(from: &ValueType, to: &ValueType) -> Option<ValueTypeStep> {
        if from.is_subtype_of(to) {
            return Some(ValueTypeStep::Subtype);
        }
        if *from == ValueType::SignedDistance && is_drawn_into(to) {
            return Some(ValueTypeStep::Drawn);
        }
        let reaches = |value_type: ValueType| from.is_subtype_of(&value_type);
        let reading = match to {
            ValueType::Integer
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
                if reaches(ValueType::Bool) =>
            {
                WireReading::BoolToNumber
            }
            ValueType::Bool if reaches(ValueType::SignedPercentage) => {
                WireReading::NumberToBool(TruthThreshold::SIGNED)
            }
            ValueType::Bool if reaches(ValueType::Number) || reaches(ValueType::Percentage) => {
                WireReading::NumberToBool(TruthThreshold::DEFAULT)
            }
            // A percentage of [0, 1] is already how present something is, 50% half there.
            ValueType::Opacity if reaches(ValueType::Number) || *from == ValueType::Percentage => {
                return Some(ValueTypeStep::Relabel);
            }
            ValueType::Number if from.percentage_range().is_some() => {
                WireReading::PercentageToNumber(PercentageToNumber::default())
            }
            ValueType::Number | ValueType::Percentage | ValueType::Opacity
                if reaches(ValueType::Radiance) && !reaches(ValueType::Number) =>
            {
                WireReading::ColorToNumber(ColorToNumber::default())
            }
            ValueType::Percentage | ValueType::SignedPercentage
                if from.percentage_range().is_some() =>
            {
                WireReading::PercentageToPercentage(PercentageToPercentage::default())
            }
            ValueType::Percentage | ValueType::SignedPercentage if reaches(ValueType::Number) => {
                return Some(ValueTypeStep::Relabel);
            }
            ValueType::Integer if reaches(ValueType::Number) => {
                WireReading::NumberToInteger(Rounding::default())
            }
            ValueType::Length if reaches(ValueType::Number) => {
                return Some(ValueTypeStep::NumberAsLength);
            }
            ValueType::Color if reaches(ValueType::Radiance) => {
                WireReading::RadianceToColor(RadianceToColor::default())
            }
            ValueType::Number if reaches(ValueType::Duration) => {
                WireReading::DurationToNumber(TimeUnit::default())
            }
            ValueType::Duration if reaches(ValueType::Number) => {
                WireReading::NumberToDuration(TimeUnit::default())
            }
            ValueType::Number if reaches(ValueType::TimePoint) => {
                WireReading::TimePointToNumber(TimeUnit::default())
            }
            // In turns: 0 to 1 is a whole turn, seconds turns per second.
            ValueType::Angle if reaches(ValueType::Number) => {
                WireReading::NumberToAngle(AngleUnit::Turns)
            }
            ValueType::Number if reaches(ValueType::Frequency) => {
                WireReading::FrequencyToNumber(FrequencyUnit::default())
            }
            ValueType::ImageSize if reaches(ValueType::Size2D) => {
                WireReading::Size2DToImageSize(Rounding::default())
            }
            _ => return None,
        };
        Some(ValueTypeStep::Reading(reading))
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
            (ValueTypeStep::Reading(reading), ValueTypeStep::Reading(other)) => {
                discriminant(reading) == discriminant(other)
            }
            (step, other) => discriminant(step) == discriminant(other),
        }
    }

    /// Whether `resolved` is what a choice of it resolves into ([`WireReading::resolved_step`]):
    /// a percentage's reading as a relabel or a remap.
    pub fn resolves_into(&self, resolved: &ValueTypeStep) -> bool {
        matches!(
            (self, resolved),
            (
                ValueTypeStep::Reading(
                    WireReading::PercentageToNumber(_) | WireReading::PercentageToPercentage(_)
                ),
                ValueTypeStep::Relabel | ValueTypeStep::Remap(_)
            )
        )
    }
}

/// Whether a shape is drawn into `to` ([`ValueTypeStep::Drawn`]): what an `Opacity` reaches by a
/// subtype (a `Number`, white at that alpha a colour), or as the same number read as another
/// ValueType (a `Percentage`, a `Length`: a coverage in [0, 1] needs no fit into its domain) - never
/// rounded into an `Integer` nor thresholded into a `Bool`.
fn is_drawn_into(to: &ValueType) -> bool {
    // Never drawn again: an `Opacity` is no `SignedDistance`.
    matches!(
        ValueTypeStep::between(&ValueType::Opacity, to),
        Some(ValueTypeStep::Subtype | ValueTypeStep::Relabel | ValueTypeStep::NumberAsLength)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Form;

    /// A signed distance is drawn into what an opacity reads as keeping its number - a number, a
    /// length (a Disk sizing a Checkerboard), a colour - never read as its distance; not into what
    /// an opacity reaches rounded or thresholded.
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
        }
        for to in [ValueType::Integer, ValueType::Bool, ValueType::Angle] {
            assert_eq!(
                ValueTypeStep::between(&ValueType::SignedDistance, &to),
                None,
                "into {to:?}"
            );
        }
    }

    /// A bare number, or what reaches one by a subtype, is read as a length; a length is never
    /// read back as a number, nor a number as a position.
    #[test]
    fn a_number_is_read_as_a_length_one_way() {
        for from in [ValueType::Number, ValueType::Integer, ValueType::Index] {
            assert_eq!(
                ValueTypeStep::between(&from, &ValueType::Length),
                Some(ValueTypeStep::NumberAsLength),
                "from {from:?}"
            );
        }
        assert_eq!(
            ValueTypeStep::between(&ValueType::Length, &ValueType::Number),
            None
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Percentage, &ValueType::Length),
            None,
            "a Percentage reaches a Number only through a reading"
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Vector2, &ValueType::Position2D),
            None
        );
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
            Some(ValueTypeStep::Reading(WireReading::RadianceToColor(
                RadianceToColor::Tonemap
            )))
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::Radiance, &ValueType::Number),
            Some(ValueTypeStep::Reading(WireReading::ColorToNumber(
                ColorToNumber::Lightness
            )))
        );
    }
}
