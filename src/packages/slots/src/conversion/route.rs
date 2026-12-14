use super::{
    Affine, ColorToNumber, FrequencyUnit, PercentageToNumber, RadianceToColor, Rounding,
    TimeUnit, TruthThreshold,
};
use crate::{AngleUnit, ColorSpaceId, ValueType};
use serde::{Deserialize, Serialize};
use utils::{OptionExt, Result};

/// The values held as the same count of numbers, each family's plain type the bare numbers
/// ([`Family::plain`]): every conversion between two ValueTypes of one family goes through it, in
/// two halves each carrying its own choice ([`Route`]). A colour is in three: one number (its
/// lightness, a grey) and its channels with or without alpha.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter)]
pub enum Family {
    Number,
    Vector2,
    Vector3,
    Vector4,
}

/// A conversion between two ValueTypes of one family through its plain type: `out` reads the
/// value as the plain type, `into` reads that as the target. A half on the side that already is the
/// plain type reads [`ReadOut::AsIs`] or [`ReadIn::AsIs`], which converts nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Route {
    pub family: Family,
    pub out: ReadOut,
    pub into: ReadIn,
}

/// A value read as its family's plain type, the first choice listed of each variant its default.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReadOut {
    /// The same numbers: a `Length`, a `Position2D`, a single `SignedDistance`'s distance. A
    /// subtype of the plain type reads as its subtype does (an `Opacity` its number), and
    /// `Radiance` shown as a `Color` reads as its linear channels.
    AsIs,
    /// A `Duration` or a `TimePoint`, in seconds by default.
    InTimeUnit(TimeUnit),
    InFrequencyUnit(FrequencyUnit),
    /// An `Angle`, in turns by default: what a number read as an angle reads in.
    InAngleUnit(AngleUnit),
    /// A percentage of a range (`Percentage`, `SignedPercentage`): as is, or its range mapped onto
    /// another, by default the target's own when it is a percentage of another range.
    OfRange(PercentageToNumber),
    /// A `Color` or `Radiance` read as one number.
    ColorAsNumber(ColorToNumber),
    /// A `Color` or `Radiance`'s channels in a colour space, its alpha the fourth into a
    /// `Vector4`: sRGB by default for a `Color`, linear sRGB for `Radiance`.
    Channels(ColorSpaceId),
}

/// The plain type of a family read as the target, the first choice listed of each variant its
/// default.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReadIn {
    /// The same numbers: a number as a `Length`, a `Vector2` as a `Position2D`. Into a supertype
    /// of the plain type it reads as the subtype does (a number into a `Color` a grey).
    AsIs,
    /// Into a `Duration` or a `TimePoint`, that many of the unit.
    InTimeUnit(TimeUnit),
    InFrequencyUnit(FrequencyUnit),
    /// Into an `Angle`, that many of the unit, turns by default: 0 to 1 a whole turn.
    InAngleUnit(AngleUnit),
    /// Into an `Integer` or an integer vector, each component; into an `ImageSize`, then at
    /// least 1.
    Rounded(Rounding),
    /// Into a `Bool`: true above the threshold.
    AboveThreshold(TruthThreshold),
    /// Into a direction: the vector scaled to a length of 1.
    Normalized,
    /// Into a `Color` or `Radiance`, the channels of a colour space, the fourth the alpha:
    /// sRGB by default into a `Color`, linear sRGB into `Radiance`.
    Channels(ColorSpaceId),
    /// `Radiance`'s linear channels shown as a `Color`: a creative choice, as the reader declares
    /// (`AcceptedEncodings::radiance_to_color`), tonemapped by default. Into an image, the
    /// encoding conversion applies it.
    ShownAsColor(RadianceToColor),
}

impl Family {
    /// The bare numbers of it.
    pub fn plain(self) -> ValueType {
        match self {
            Family::Number => ValueType::Number,
            Family::Vector2 => ValueType::Vector2,
            Family::Vector3 => ValueType::Vector3,
            Family::Vector4 => ValueType::Vector4,
        }
    }
}

impl ValueType {
    /// The families it is held in, as many numbers ([`Family`]): none for a ValueType that reads
    /// as no plain numbers (a `Rotation2D`, a `Date`, an `Enum`).
    pub fn families(self) -> &'static [Family] {
        match self {
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Bool
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Angle
            | ValueType::Duration
            | ValueType::TimePoint
            | ValueType::Frequency => &[Family::Number],
            ValueType::Color | ValueType::Radiance => {
                &[Family::Number, Family::Vector3, Family::Vector4]
            }
            ValueType::Vector2
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Direction2D
            | ValueType::Size2D
            | ValueType::IntVector2
            | ValueType::ImageSize => &[Family::Vector2],
            ValueType::Vector3
            | ValueType::Position3D
            | ValueType::Displacement3D
            | ValueType::Direction3D
            | ValueType::IntVector3 => &[Family::Vector3],
            ValueType::Vector4 | ValueType::IntVector4 => &[Family::Vector4],
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::ImageStorage
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Matrix3
            | ValueType::Matrix4 => &[],
        }
    }
}

impl Route {
    /// The route from `from` to `to`, another ValueType, at its defaults: through the first family
    /// of `to`'s that `from` is in too, so a `Color` into a `Number` reads its lightness and into a
    /// `Vector3` its channels. `None` where they share none, or where `to` takes no reading of it.
    pub fn between(from: ValueType, to: ValueType) -> Option<Route> {
        let family = (to.families().iter().copied()).find(|family| from.families().contains(family))?;
        Some(Route {
            family,
            out: ReadOut::default_of(from, to, family)?,
            into: ReadIn::default_of(to, from, family)?,
        })
    }

    /// Whether it is the same route as `other`, whatever each half chooses.
    pub fn is_same_route_as(&self, other: &Route) -> bool {
        self.family == other.family
            && self.out.is_same_reading_as(&other.out)
            && self.into.is_same_reading_as(&other.into)
    }

    /// Whether it converts the numbers it carries not at all: both halves as is.
    pub fn keeps_the_numbers(&self) -> bool {
        (self.out, self.into) == (ReadOut::AsIs, ReadIn::AsIs)
    }
}

impl ReadOut {
    /// How a value of `from` reads as the plain type of `family`, on its way to `to`.
    fn default_of(from: ValueType, to: ValueType, family: Family) -> Option<ReadOut> {
        Some(match (from, family) {
            (ValueType::Percentage | ValueType::SignedPercentage, _) => {
                ReadOut::OfRange(match to.percentage_range() {
                    Some(range) => PercentageToNumber::Remap(range),
                    None => PercentageToNumber::AsIs,
                })
            }
            (ValueType::Duration | ValueType::TimePoint, _) => {
                ReadOut::InTimeUnit(TimeUnit::default())
            }
            (ValueType::Frequency, _) => ReadOut::InFrequencyUnit(FrequencyUnit::default()),
            (ValueType::Angle, _) => ReadOut::InAngleUnit(AngleUnit::Turns),
            (ValueType::Color | ValueType::Radiance, Family::Number) => {
                ReadOut::ColorAsNumber(ColorToNumber::default())
            }
            (ValueType::Color | ValueType::Radiance, Family::Vector2) => return None,
            (ValueType::Color, Family::Vector3 | Family::Vector4) => {
                ReadOut::Channels(ColorSpaceId::Srgb)
            }
            (ValueType::Radiance, Family::Vector3 | Family::Vector4) => {
                ReadOut::Channels(ColorSpaceId::LinearSrgb)
            }
            _ => ReadOut::AsIs,
        })
    }

    /// Whether the wire may read it another way.
    pub fn has_choice(&self) -> bool {
        match self {
            ReadOut::AsIs => false,
            ReadOut::InTimeUnit(_)
            | ReadOut::InFrequencyUnit(_)
            | ReadOut::InAngleUnit(_)
            | ReadOut::OfRange(_)
            | ReadOut::ColorAsNumber(_)
            | ReadOut::Channels(_) => true,
        }
    }

    /// Whether it is the same kind of reading as `other`, whatever each one chooses.
    pub fn is_same_reading_as(&self, other: &ReadOut) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// The remap a percentage of `from`'s range reading onto another applies: `None` for any other
    /// reading. An internal error on a remap of a ValueType that is no percentage of a range.
    pub fn remap_of(&self, from: ValueType) -> Result<Option<Affine>> {
        let ReadOut::OfRange(PercentageToNumber::Remap(onto)) = self else {
            return Ok(None);
        };
        let range = from.percentage_range().with_internal_context(|| {
            format!("remapping a {from:?}, which is no percentage of a range")
        })?;
        Ok(Some(range.onto(*onto)))
    }
}

impl ReadIn {
    /// How the plain type of `family` reads as `to`, coming from `from`; `None` for a ValueType
    /// no plain number is read as: an `Index`, which an arbitrary number could make negative, is
    /// held as an `Integer` (`ValueType::held_as`).
    fn default_of(to: ValueType, from: ValueType, family: Family) -> Option<ReadIn> {
        Some(match (to, family) {
            (ValueType::Index, _) => return None,
            (ValueType::Integer | ValueType::IntVector2 | ValueType::IntVector3, _)
            | (ValueType::IntVector4 | ValueType::ImageSize, _) => {
                ReadIn::Rounded(Rounding::default())
            }
            // The middle of a signed range: true when positive.
            (ValueType::Bool, _) => ReadIn::AboveThreshold(match from {
                ValueType::SignedPercentage | ValueType::SignedDistance => TruthThreshold::SIGNED,
                _ => TruthThreshold::DEFAULT,
            }),
            (ValueType::Duration | ValueType::TimePoint, _) => {
                ReadIn::InTimeUnit(TimeUnit::default())
            }
            (ValueType::Frequency, _) => ReadIn::InFrequencyUnit(FrequencyUnit::default()),
            // In turns: 0 to 1 is a whole turn, seconds turns per second.
            (ValueType::Angle, _) => ReadIn::InAngleUnit(AngleUnit::Turns),
            (ValueType::Direction2D | ValueType::Direction3D, _) => ReadIn::Normalized,
            (ValueType::Color, Family::Vector3 | Family::Vector4) => {
                ReadIn::Channels(ColorSpaceId::Srgb)
            }
            (ValueType::Radiance, Family::Vector3 | Family::Vector4) => {
                ReadIn::Channels(ColorSpaceId::LinearSrgb)
            }
            _ => ReadIn::AsIs,
        })
    }

    /// Whether the wire may read it another way.
    pub fn has_choice(&self) -> bool {
        match self {
            ReadIn::AsIs | ReadIn::Normalized => false,
            ReadIn::InTimeUnit(_)
            | ReadIn::InFrequencyUnit(_)
            | ReadIn::InAngleUnit(_)
            | ReadIn::Rounded(_)
            | ReadIn::AboveThreshold(_)
            | ReadIn::Channels(_)
            | ReadIn::ShownAsColor(_) => true,
        }
    }

    /// Whether it is the same kind of reading as `other`, whatever each one chooses.
    pub fn is_same_reading_as(&self, other: &ReadIn) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

impl TimeUnit {
    /// The seconds one of it lasts.
    pub fn seconds_per_unit(self) -> f64 {
        match self {
            TimeUnit::Seconds => 1.,
            TimeUnit::Milliseconds => 0.001,
            TimeUnit::Minutes => 60.,
            TimeUnit::Beats(tempo) => 60. / tempo.in_bpm(),
        }
    }
}

impl FrequencyUnit {
    /// The hertz one of it is.
    pub fn hertz_per_unit(self) -> f64 {
        match self {
            FrequencyUnit::Hertz => 1.,
            FrequencyUnit::Bpm => 1. / 60.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator;

    fn all_value_types() -> impl Iterator<Item = ValueType> {
        ValueType::iter()
    }

    /// Every pair of ValueTypes sharing a family has a route, but into an `Index`; no pair sharing
    /// none has one.
    #[test]
    fn a_route_joins_every_pair_of_one_family() {
        for from in all_value_types() {
            for to in all_value_types() {
                let shares = (from.families().iter()).any(|family| to.families().contains(family));
                let route = Route::between(from, to);
                if to == ValueType::Index || !shares {
                    assert_eq!(route, None, "{from:?} into {to:?}");
                } else {
                    let route = route.unwrap_or_else(|| panic!("{from:?} into {to:?}"));
                    assert!(from.families().contains(&route.family));
                    assert!(to.families().contains(&route.family));
                }
            }
        }
    }

    /// A colour reads as one number into one number and as its channels into a vector, which read
    /// back into it as channels too.
    #[test]
    fn the_family_follows_the_target() {
        let route = |from, to| Route::between(from, to).unwrap();
        assert_eq!(
            route(ValueType::Color, ValueType::Number).out,
            ReadOut::ColorAsNumber(ColorToNumber::Lightness)
        );
        assert_eq!(
            route(ValueType::Color, ValueType::Vector3),
            Route {
                family: Family::Vector3,
                out: ReadOut::Channels(ColorSpaceId::Srgb),
                into: ReadIn::AsIs,
            }
        );
        assert_eq!(
            route(ValueType::Vector4, ValueType::Radiance).into,
            ReadIn::Channels(ColorSpaceId::LinearSrgb)
        );
        assert_eq!(
            route(ValueType::Length, ValueType::Color),
            Route {
                family: Family::Number,
                out: ReadOut::AsIs,
                into: ReadIn::AsIs,
            },
            "a grey"
        );
    }

    /// A time point reads into an angle in seconds then turns: one turn a second.
    #[test]
    fn a_route_reads_each_half_in_its_own_unit() {
        assert_eq!(
            Route::between(ValueType::TimePoint, ValueType::Angle),
            Some(Route {
                family: Family::Number,
                out: ReadOut::InTimeUnit(TimeUnit::Seconds),
                into: ReadIn::InAngleUnit(AngleUnit::Turns),
            })
        );
        assert_eq!(
            Route::between(ValueType::Vector2, ValueType::Direction2D).map(|route| route.into),
            Some(ReadIn::Normalized)
        );
        assert_eq!(
            Route::between(ValueType::Percentage, ValueType::SignedPercentage)
                .map(|route| route.out),
            Some(ReadOut::OfRange(PercentageToNumber::Remap(
                crate::ValueRange::new(-1., 1.)
            ))),
            "a percentage is remapped onto the other's range by default"
        );
    }
}
