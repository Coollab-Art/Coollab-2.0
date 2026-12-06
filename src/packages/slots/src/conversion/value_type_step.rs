use super::{
    Affine, ColorToNumber, FrequencyUnit, PercentageToNumber, PercentageToPercentage,
    RadianceToColor, Rounding, TimeUnit, TruthThreshold, WireReading,
};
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
    /// The same numbers, read as another ValueType: a number read as a percentage of a range
    /// (`Percentage`, `SignedPercentage`) or as an `Opacity`, which a [`Fit`](super::Fit) may bring
    /// into its range, a `Percentage` read as an `Opacity`, or a percentage read as is, which a
    /// reading resolves into ([`WireReading::resolved_step`]).
    Relabel,
    /// A percentage of a range read as a number or as the other percentage, its range mapped onto
    /// another: what a reading remapping it resolves into ([`WireReading::resolved_step`]), never
    /// offered.
    Remap(Affine),
    /// A bare number read as a `Length`, the same value, taken in the provisional scene units
    /// (`LengthUnit::SceneUnits`): a length of 1 is half the image's height. Only a number into a
    /// length, never back, which would forget its unit. See `315-Lifting and the Domain Rule.md`.
    // TODO(Slots) step 5b's unit design (`Length Unit.md`) decides which unit a bare number is
    // taken in, replacing this one rule.
    NumberAsLength,
    /// An enum of a Rust type into the position of its label among the type's labels
    /// (`EnumValueBridge::labels`), its int ignored, so a value saved before the options were
    /// reordered still selects its option: inserted by the code that knows the type, never
    /// offered on a wire. Errs on a label that is no option. See `86-Enum Value Model.md`.
    EnumPosition(&'static [&'static str]),
    /// As a wire reads it.
    Reading(WireReading),
    /// A `SignedDistance` shown as a `Color` - or as any colour ValueType one is a subtype of, a
    /// `Radiance`: its shape drawn, white inside, transparent outside, antialiased over the
    /// footprint its consumer evaluates it at (`footprint()`: a pixel). Never asked about, as a
    /// subtype; only from a function of a position, which a footprint is the size of an area of.
    Drawn,
    /// An `Opacity` shown as a `Color` - or as any colour ValueType one is a subtype of, a
    /// `Radiance`: white at that alpha, never a number's opaque grey. Never asked about, as a
    /// subtype. See `324-Sprites Draw Any Image.md`.
    WhiteAtAlpha,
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
        if let Some(white) = white_at_alpha(from, to) {
            return Some(white);
        }
        if from.is_subtype_of(to) {
            return Some(ValueTypeStep::Subtype);
        }
        if *from == ValueType::SignedDistance
            && (*to == ValueType::Color || ValueType::Color.is_subtype_of(to))
        {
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
            ValueType::Number if reaches(ValueType::TimePoint) => {
                WireReading::TimePointToNumber(TimeUnit::default())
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

    /// The step a single value of `from` takes into `to` that no one is asked about, which a
    /// compiler inserts by itself: a subtype's - an opacity's white at its alpha into a colour -
    /// both optional or neither. `None` for any other pair - a number read as a length too, which
    /// a number that may be negative reaches through a fit into the length's domain, chosen on its
    /// wire ([`Offer::is_implicit`](super::Offer::is_implicit)).
    pub fn implicit_between(from: &SlotType, to: &SlotType) -> Option<ValueTypeStep> {
        let (Some(from_value_type), Some(to_value_type)) =
            (from.single_value_type(), to.single_value_type())
        else {
            return None;
        };
        (from.is_optional() == to.is_optional() && from.is_subtype_of(to)).then(|| {
            white_at_alpha(from_value_type, to_value_type).unwrap_or(ValueTypeStep::Subtype)
        })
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

/// [`ValueTypeStep::WhiteAtAlpha`] from an `Opacity` into a colour ValueType.
fn white_at_alpha(from: &ValueType, to: &ValueType) -> Option<ValueTypeStep> {
    (*from == ValueType::Opacity && (*to == ValueType::Color || ValueType::Color.is_subtype_of(to)))
        .then_some(ValueTypeStep::WhiteAtAlpha)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Form;

    /// A signed distance is drawn as a colour, and read as no number: negative inside, it is no
    /// `Length` either.
    #[test]
    fn a_signed_distance_is_drawn_as_a_colour_and_is_no_length() {
        assert!(!ValueType::SignedDistance.is_subtype_of(&ValueType::Length));
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Length),
            None
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Color),
            Some(ValueTypeStep::Drawn)
        );
        assert_eq!(
            ValueTypeStep::between(&ValueType::SignedDistance, &ValueType::Radiance),
            Some(ValueTypeStep::Drawn)
        );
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
        let image = |value_type| SlotType::Leaf(LeafType::of(value_type, Form::IMAGE));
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
                ColorToNumber::Luminance
            )))
        );
    }
}
