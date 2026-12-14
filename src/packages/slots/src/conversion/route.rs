use super::{
    Affine, ColorToNumber, FrequencyUnit, PercentageToNumber, RadianceToColor, Rounding, Tempo,
    TimeUnit, TruthThreshold, ValueRange,
};
use crate::{AngleUnit, ColorSpaceId, ValueType};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;
use utils::{OptionExt, Result};

/// The bare numbers a value is held as, one to four: every conversion between two ValueTypes
/// held as the same count goes through it, in two halves each carrying its own choice
/// ([`Route`]). A colour is held as three of them: one number (its lightness, a grey), and its
/// channels without or with alpha.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter)]
pub enum PlainType {
    Number,
    Vector2,
    Vector3,
    Vector4,
}

/// A conversion between two ValueTypes through a plain type both are held as: `read_out` reads
/// the value as the plain type, `read_in` reads that as the target. A half on the side that
/// already is the plain type reads [`ReadOut::AsIs`] or [`ReadIn::AsIs`], which converts nothing.
/// Each half's default depends on the pair ([`Route::between`]). See
/// `367-Conversion Routes.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Route {
    pub through: PlainType,
    pub read_out: ReadOut,
    pub read_in: ReadIn,
}

/// A value read as a plain type.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReadOut {
    /// The same numbers: a `Length`, a `Position2D`, a single `SignedDistance`'s distance. A
    /// subtype of the plain type reads as its subtype does (an `Opacity` its number), and
    /// `Radiance` shown as a `Color` reads as its linear channels.
    AsIs,
    /// A `Duration` or a `TimePoint`.
    InTimeUnit(TimeUnit),
    InFrequencyUnit(FrequencyUnit),
    /// An `Angle`.
    InAngleUnit(AngleUnit),
    /// A percentage of a range (`Percentage`, `SignedPercentage`): as is, or its range mapped onto
    /// another.
    OfRange(PercentageToNumber),
    /// A `Color` or `Radiance` read as one number.
    ColorAsNumber(ColorToNumber),
    /// A `Color` or `Radiance`'s channels in a colour space, its alpha the fourth into a
    /// `Vector4`.
    Channels(ColorSpaceId),
}

/// A plain type read as the target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReadIn {
    /// The same numbers: a number as a `Length`, a `Vector2` as a `Position2D`. Into a supertype
    /// of the plain type it reads as the subtype does (a number into a `Color` a grey).
    AsIs,
    /// Into a `Duration` or a `TimePoint`, that many of the unit.
    InTimeUnit(TimeUnit),
    InFrequencyUnit(FrequencyUnit),
    /// Into an `Angle`, that many of the unit.
    InAngleUnit(AngleUnit),
    /// Into an `Integer` or an integer vector, each component; into an `ImageSize`, then at
    /// least 1.
    Rounded(Rounding),
    /// Into an `Integer`, an integer vector or an `ImageSize`, numbers already whole (a `Bool`'s,
    /// an `Integer`'s): nothing to round, an `ImageSize` still at least 1.
    Whole,
    /// Into a `Bool`: true above the threshold.
    AboveThreshold(TruthThreshold),
    /// Into a direction: the vector scaled to a length of 1.
    Normalized,
    /// Into a `Color` or `Radiance`, the channels of a colour space, the fourth the alpha.
    Channels(ColorSpaceId),
    /// `Radiance`'s linear channels shown as a `Color`: a creative choice, as the reader declares
    /// (`AcceptedEncodings::radiance_to_color`), tonemapped by default. Into an image, the
    /// encoding conversion applies it.
    ShownAsColor(RadianceToColor),
}

/// What an angle is read in, both ways, where the wire chose no unit: 0 to 1 a whole turn, so a
/// time in seconds turns once a second.
const ANGLE_UNIT_BY_DEFAULT: AngleUnit = AngleUnit::Turns;

impl PlainType {
    pub fn value_type(self) -> ValueType {
        match self {
            PlainType::Number => ValueType::Number,
            PlainType::Vector2 => ValueType::Vector2,
            PlainType::Vector3 => ValueType::Vector3,
            PlainType::Vector4 => ValueType::Vector4,
        }
    }
}

impl ValueType {
    /// The plain types it is held as ([`PlainType`]), in the order a route prefers them, one
    /// number first: none for a ValueType held as no plain numbers (a `Rotation2D`, a `Date`, an
    /// `Enum`).
    pub fn plain_types(self) -> &'static [PlainType] {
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
            | ValueType::Frequency => &[PlainType::Number],
            ValueType::Color | ValueType::Radiance => {
                &[PlainType::Number, PlainType::Vector3, PlainType::Vector4]
            }
            ValueType::Vector2
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Direction2D
            | ValueType::Size2D
            | ValueType::IntVector2
            | ValueType::ImageSize => &[PlainType::Vector2],
            ValueType::Vector3
            | ValueType::Position3D
            | ValueType::Displacement3D
            | ValueType::Direction3D
            | ValueType::IntVector3 => &[PlainType::Vector3],
            ValueType::Vector4 | ValueType::IntVector4 => &[PlainType::Vector4],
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
    /// The route from `from` to `to`, another ValueType, at its defaults: through the first plain
    /// type of `to`'s that `from` is held as too, so a `Color` into a `Number` reads its lightness
    /// and into a `Vector3` its channels - but a colour into another through its four channels,
    /// `Radiance` shown as a `Color`. `None` where they share none, or where `to` takes no
    /// reading of it.
    pub fn between(from: ValueType, to: ValueType) -> Option<Route> {
        let through = if from.is_color() && to.is_color() {
            PlainType::Vector4
        } else {
            (to.plain_types().iter().copied())
                .find(|through| from.plain_types().contains(through))?
        };
        Some(Route {
            through,
            read_out: ReadOut::default_of(from, to, through)?,
            read_in: ReadIn::default_of(from, to, through)?,
        })
    }

    /// It, each half `read_out` and `read_in` where given.
    pub fn with_halves(self, read_out: Option<ReadOut>, read_in: Option<ReadIn>) -> Route {
        Route {
            read_out: read_out.unwrap_or(self.read_out),
            read_in: read_in.unwrap_or(self.read_in),
            ..self
        }
    }

    /// Whether it is the same route as `other`, whatever each half chooses.
    pub fn is_same_route_as(&self, other: &Route) -> bool {
        self.through == other.through
            && self.read_out.is_same_reading_as(&other.read_out)
            && self.read_in.is_same_reading_as(&other.read_in)
    }

    /// Whether it converts the numbers it carries not at all: both halves as is.
    pub fn keeps_the_numbers(&self) -> bool {
        (self.read_out, self.read_in) == (ReadOut::AsIs, ReadIn::AsIs)
    }

    /// Whether it reads bare numbers of `from` as a `to` measured in the frame's unit (a number
    /// as a `Length`, a vector as a `Position2D`): the same numbers, now a multiple of that unit.
    pub fn measures_bare_numbers(&self, from: ValueType, to: ValueType) -> bool {
        self.keeps_the_numbers() && to.is_in_frame_units() && !from.is_in_frame_units()
    }
}

impl ReadOut {
    /// How a value of `from` reads as `through` by default, on its way to `to`.
    fn default_of(from: ValueType, to: ValueType, through: PlainType) -> Option<ReadOut> {
        Some(match from {
            ValueType::Percentage | ValueType::SignedPercentage => {
                ReadOut::OfRange(match to.percentage_range() {
                    Some(range) => PercentageToNumber::Remap(range),
                    None => PercentageToNumber::AsIs,
                })
            }
            ValueType::Duration | ValueType::TimePoint => ReadOut::InTimeUnit(TimeUnit::default()),
            ValueType::Frequency => ReadOut::InFrequencyUnit(FrequencyUnit::default()),
            ValueType::Angle => ReadOut::InAngleUnit(ANGLE_UNIT_BY_DEFAULT),
            ValueType::Color | ValueType::Radiance if through == PlainType::Number => {
                ReadOut::ColorAsNumber(ColorToNumber::default())
            }
            // Shown as a colour from its linear channels.
            ValueType::Radiance if to == ValueType::Color => ReadOut::AsIs,
            ValueType::Color => ReadOut::Channels(ColorSpaceId::Srgb),
            ValueType::Radiance => ReadOut::Channels(ColorSpaceId::LinearSrgb),
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Bool
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Vector2
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Direction2D
            | ValueType::Size2D
            | ValueType::IntVector2
            | ValueType::ImageSize
            | ValueType::Vector3
            | ValueType::Position3D
            | ValueType::Displacement3D
            | ValueType::Direction3D
            | ValueType::IntVector3
            | ValueType::Vector4
            | ValueType::IntVector4 => ReadOut::AsIs,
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
            | ValueType::Matrix4 => return None,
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

    /// Each choice of its kind, one remap and the default tempo standing for the many: what a
    /// test of every reading goes through.
    pub fn choices_of_its_kind(self) -> Vec<ReadOut> {
        match self {
            ReadOut::AsIs => vec![ReadOut::AsIs],
            ReadOut::InTimeUnit(_) => time_units().map(ReadOut::InTimeUnit).collect(),
            ReadOut::InFrequencyUnit(_) => FrequencyUnit::iter()
                .map(ReadOut::InFrequencyUnit)
                .collect(),
            ReadOut::InAngleUnit(_) => AngleUnit::iter().map(ReadOut::InAngleUnit).collect(),
            ReadOut::OfRange(_) => [
                PercentageToNumber::AsIs,
                PercentageToNumber::Remap(ValueRange::new(-1., 3.)),
            ]
            .map(ReadOut::OfRange)
            .to_vec(),
            ReadOut::ColorAsNumber(_) => {
                ColorToNumber::iter().map(ReadOut::ColorAsNumber).collect()
            }
            ReadOut::Channels(_) => ColorSpaceId::iter().map(ReadOut::Channels).collect(),
        }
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
    /// How `through` reads as `to` by default, coming from `from`; `None` for a ValueType no plain
    /// number is read as: an `Index`, which an arbitrary number could make negative, is held as an
    /// `Integer` (`ValueType::held_as`).
    fn default_of(from: ValueType, to: ValueType, through: PlainType) -> Option<ReadIn> {
        Some(match to {
            ValueType::Index => return None,
            ValueType::Integer
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::ImageSize => {
                if from.is_integer() || from == ValueType::Bool {
                    ReadIn::Whole
                } else {
                    ReadIn::Rounded(Rounding::default())
                }
            }
            ValueType::Bool => ReadIn::AboveThreshold(match from {
                // The middle of a signed range: true when positive.
                ValueType::SignedPercentage | ValueType::SignedDistance => TruthThreshold::SIGNED,
                _ => TruthThreshold::DEFAULT,
            }),
            ValueType::Duration | ValueType::TimePoint => ReadIn::InTimeUnit(TimeUnit::default()),
            ValueType::Frequency => ReadIn::InFrequencyUnit(FrequencyUnit::default()),
            ValueType::Angle => ReadIn::InAngleUnit(ANGLE_UNIT_BY_DEFAULT),
            ValueType::Direction2D | ValueType::Direction3D => ReadIn::Normalized,
            // A grey.
            ValueType::Color | ValueType::Radiance if through == PlainType::Number => ReadIn::AsIs,
            ValueType::Color if from == ValueType::Radiance => {
                ReadIn::ShownAsColor(RadianceToColor::default())
            }
            ValueType::Color => ReadIn::Channels(ColorSpaceId::Srgb),
            ValueType::Radiance => ReadIn::Channels(ColorSpaceId::LinearSrgb),
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Vector2
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Size2D
            | ValueType::Vector3
            | ValueType::Position3D
            | ValueType::Displacement3D
            | ValueType::Vector4 => ReadIn::AsIs,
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
            | ValueType::Matrix4 => return None,
        })
    }

    /// Whether the wire may read it another way.
    pub fn has_choice(&self) -> bool {
        match self {
            ReadIn::AsIs | ReadIn::Whole | ReadIn::Normalized => false,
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

    /// Each choice of its kind, two thresholds and the default tempo standing for the many: what
    /// a test of every reading goes through.
    pub fn choices_of_its_kind(self) -> Vec<ReadIn> {
        match self {
            ReadIn::AsIs | ReadIn::Whole | ReadIn::Normalized => vec![self],
            ReadIn::InTimeUnit(_) => time_units().map(ReadIn::InTimeUnit).collect(),
            ReadIn::InFrequencyUnit(_) => {
                FrequencyUnit::iter().map(ReadIn::InFrequencyUnit).collect()
            }
            ReadIn::InAngleUnit(_) => AngleUnit::iter().map(ReadIn::InAngleUnit).collect(),
            ReadIn::Rounded(_) => Rounding::iter().map(ReadIn::Rounded).collect(),
            ReadIn::AboveThreshold(_) => [TruthThreshold::DEFAULT, TruthThreshold::SIGNED]
                .map(ReadIn::AboveThreshold)
                .to_vec(),
            ReadIn::Channels(_) => ColorSpaceId::iter().map(ReadIn::Channels).collect(),
            ReadIn::ShownAsColor(_) => RadianceToColor::iter().map(ReadIn::ShownAsColor).collect(),
        }
    }
}

/// Every unit of time, beats at the default tempo.
fn time_units() -> impl Iterator<Item = TimeUnit> {
    [
        TimeUnit::Seconds,
        TimeUnit::Milliseconds,
        TimeUnit::Minutes,
        TimeUnit::Beats(Tempo::DEFAULT),
    ]
    .into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pair of ValueTypes held as a plain type in common has a route, but into an `Index`;
    /// no pair holding none in common has one.
    #[test]
    fn a_route_joins_every_pair_of_one_plain_type() {
        for from in ValueType::iter() {
            for to in ValueType::iter() {
                let shares =
                    (from.plain_types().iter()).any(|through| to.plain_types().contains(through));
                let route = Route::between(from, to);
                if to == ValueType::Index || !shares {
                    assert_eq!(route, None, "{from:?} into {to:?}");
                } else {
                    let route = route.unwrap_or_else(|| panic!("{from:?} into {to:?}"));
                    assert!(from.plain_types().contains(&route.through));
                    assert!(to.plain_types().contains(&route.through));
                }
            }
        }
    }

    /// A colour reads as one number into one number and as its channels into a vector, which read
    /// back into it as channels too; into another colour, through its four channels.
    #[test]
    fn the_plain_type_follows_the_target() {
        let route = |from, to| Route::between(from, to).unwrap();
        assert_eq!(
            route(ValueType::Color, ValueType::Number).read_out,
            ReadOut::ColorAsNumber(ColorToNumber::Lightness)
        );
        assert_eq!(
            route(ValueType::Color, ValueType::Vector3),
            Route {
                through: PlainType::Vector3,
                read_out: ReadOut::Channels(ColorSpaceId::Srgb),
                read_in: ReadIn::AsIs,
            }
        );
        assert_eq!(
            route(ValueType::Vector4, ValueType::Radiance).read_in,
            ReadIn::Channels(ColorSpaceId::LinearSrgb)
        );
        assert_eq!(
            route(ValueType::Length, ValueType::Color),
            Route {
                through: PlainType::Number,
                read_out: ReadOut::AsIs,
                read_in: ReadIn::AsIs,
            },
            "a grey"
        );
        assert_eq!(
            route(ValueType::Radiance, ValueType::Color),
            Route {
                through: PlainType::Vector4,
                read_out: ReadOut::AsIs,
                read_in: ReadIn::ShownAsColor(RadianceToColor::Tonemap),
            },
            "light shown, never a grey of its lightness"
        );
    }

    /// A time point reads into an angle in seconds then turns: one turn a second.
    #[test]
    fn a_route_takes_each_half_s_default() {
        assert_eq!(
            Route::between(ValueType::TimePoint, ValueType::Angle),
            Some(Route {
                through: PlainType::Number,
                read_out: ReadOut::InTimeUnit(TimeUnit::Seconds),
                read_in: ReadIn::InAngleUnit(AngleUnit::Turns),
            })
        );
        assert_eq!(
            Route::between(ValueType::Vector2, ValueType::Direction2D).map(|route| route.read_in),
            Some(ReadIn::Normalized)
        );
        assert_eq!(
            Route::between(ValueType::Percentage, ValueType::SignedPercentage)
                .map(|route| route.read_out),
            Some(ReadOut::OfRange(PercentageToNumber::Remap(
                ValueRange::new(-1., 1.)
            ))),
            "a percentage is remapped onto the other's range by default"
        );
    }

    /// Numbers already whole are read into integers with nothing to round; others are rounded,
    /// as the wire chooses.
    #[test]
    fn only_numbers_not_whole_offer_a_rounding() {
        for (from, to) in [
            (ValueType::Bool, ValueType::Integer),
            (ValueType::IntVector2, ValueType::ImageSize),
            (ValueType::ImageSize, ValueType::IntVector2),
        ] {
            let read_in = Route::between(from, to).map(|route| route.read_in);
            assert_eq!(read_in, Some(ReadIn::Whole), "{from:?} into {to:?}");
            assert!(!ReadIn::Whole.has_choice());
        }
        assert_eq!(
            Route::between(ValueType::Size2D, ValueType::ImageSize).map(|route| route.read_in),
            Some(ReadIn::Rounded(Rounding::Round))
        );
    }
}
