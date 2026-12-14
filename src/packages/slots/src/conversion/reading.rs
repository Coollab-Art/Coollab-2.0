use super::{ValueRange, ValueTypeStep};
use crate::{AngleUnit, ValueType};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, OptionExt, Result};

/// A value of one ValueType read as another, the way a wire chooses: one
/// variant per pair of ValueTypes, each with only its own choices, the first one
/// listed being the default.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum WireReading {
    NumberToInteger(Rounding),
    /// A percentage of a range (`Percentage`, `SignedPercentage`) read as a `Number`.
    PercentageToNumber(PercentageToNumber),
    /// One percentage of a range read as the other: `Percentage` as `SignedPercentage`, or back.
    PercentageToPercentage(PercentageToPercentage),
    /// `Radiance` shown as a `Color`: a creative choice, as the reader
    /// declares (`AcceptedEncodings::radiance_to_color`), tonemapped by default. Into
    /// an image, the encoding conversion applies it, as an alpha step.
    RadianceToColor(RadianceToColor),
    /// A `Color` or `Radiance` read as one number, a `Color` widened to
    /// `Radiance` first.
    ColorToNumber(ColorToNumber),
    DurationToNumber(TimeUnit),
    /// A number read as a `Duration` of that many of the unit.
    NumberToDuration(TimeUnit),
    TimePointToNumber(TimeUnit),
    /// A number read as an `Angle` of that many of the unit.
    NumberToAngle(AngleUnit),
    FrequencyToNumber(FrequencyUnit),
    /// Each axis rounded, then at least 1.
    Size2DToImageSize(Rounding),
    /// 1 for true, 0 for false ([`bool_as_number`]), into a kind of number
    /// a Bool is no subtype of (`Integer`, `Percentage`): into a `Number`,
    /// it is a subtype.
    BoolToNumber,
    /// True above the threshold ([`number_as_bool`]).
    NumberToBool(TruthThreshold),
}

#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum Rounding {
    #[default]
    Round,
    Floor,
    Ceil,
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum PercentageToNumber {
    /// 0.7 stays 0.7. The default where the wire stores nothing: connecting one into an input
    /// showing a range with both ends stores a remap onto it ([`Offer::choice_on_plugging`](super::Offer::choice_on_plugging)).
    #[default]
    AsIs,
    /// The percentage's range ([`ValueType::percentage_range`]) mapped onto a range the wire owns.
    Remap(ValueRange),
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum PercentageToPercentage {
    /// The range of one mapped onto the other's: 0% to 100% onto -100% to 100%, 50% landing on 0%.
    #[default]
    Remap,
    /// 0.7 stays 0.7: 70% of either range.
    AsIs,
}

/// See `271-Color and Radiance.md`.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum RadianceToColor {
    /// ACES fitted (Stephen Hill's fit of the RRT and ODT), in linear light.
    // TODO(Color) other tonemap operators, as a parameter of this one.
    #[default]
    Tonemap,
    /// Each channel into [0, 1], a highlight's hue shifting as it clips.
    Clamp,
    // TODO(Color) an "as is" reading, its channels kept past 1 (a Color of `Overshoot` range),
    // once HDR effect chains exist: a Radiance into Mix Colors is tonemapped before it mixes.
}

/// How a colour reads as a number.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum ColorToNumber {
    /// Its Oklab lightness, the inverse of a number read as a grey ([`SubtypeReading::Grey`]): a
    /// grey goes round trip unchanged, and greys evenly spaced in number look evenly spaced. See
    /// `340-Grey as Lightness.md`.
    ///
    /// [`SubtypeReading::Grey`]: crate::SubtypeReading::Grey
    #[default]
    #[serde(alias = "Luminance")]
    Lightness,
    /// The mean of its linear red, green and blue.
    Average,
}

/// The weights of linear red, green and blue summing into a colour's luminance, Rec. 709's: the
/// one source of every luminance computed, on the CPU and in a shader. What a brightness keeps
/// or pushes by (`HirImagePixels`' `KeepPixelsBy::Brightness`, Push by Image), never a wire's
/// reading.
pub const REC_709_LUMINANCE_WEIGHTS: [f32; 3] = [0.2126, 0.7152, 0.0722];

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum TimeUnit {
    #[default]
    Seconds,
    Milliseconds,
    Minutes,
    /// Beats at a tempo, which the wire owns.
    Beats(Tempo),
}

/// Beats per minute.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tempo(pub FloatBits<f64>);

/// The number above which a number reads as true.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TruthThreshold(pub FloatBits<f64>);

#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum FrequencyUnit {
    #[default]
    Hertz,
    /// Beats per minute: 60 per hertz.
    Bpm,
}

impl Tempo {
    /// What a wire reading beats starts at.
    pub const DEFAULT: Tempo = Tempo(FloatBits(120.));

    pub fn in_bpm(self) -> f64 {
        self.0.0
    }
}

impl WireReading {
    /// Whether the wire may read it another way: all but a bool as a kind of
    /// number it is no subtype of, which it reads the one way there is.
    pub fn has_choice(&self) -> bool {
        match self {
            WireReading::BoolToNumber => false,
            WireReading::NumberToInteger(_)
            | WireReading::PercentageToNumber(_)
            | WireReading::PercentageToPercentage(_)
            | WireReading::RadianceToColor(_)
            | WireReading::ColorToNumber(_)
            | WireReading::DurationToNumber(_)
            | WireReading::NumberToDuration(_)
            | WireReading::TimePointToNumber(_)
            | WireReading::NumberToAngle(_)
            | WireReading::FrequencyToNumber(_)
            | WireReading::Size2DToImageSize(_)
            | WireReading::NumberToBool(_) => true,
        }
    }

    /// The step it applies between `from` and `to`: a percentage's remap worked out into an
    /// [`Affine`](super::Affine) ([`ValueTypeStep::Remap`]), a percentage read as is a
    /// [`ValueTypeStep::Relabel`], any other reading itself. An internal error on a percentage's
    /// reading between ValueTypes that are no percentages.
    pub fn resolved_step(self, from: ValueType, to: ValueType) -> Result<ValueTypeStep> {
        Ok(match self {
            WireReading::PercentageToNumber(PercentageToNumber::Remap(onto)) => {
                ValueTypeStep::Remap(percentage_range_of(from)?.onto(onto))
            }
            WireReading::PercentageToPercentage(PercentageToPercentage::Remap) => {
                ValueTypeStep::Remap(percentage_range_of(from)?.onto(percentage_range_of(to)?))
            }
            WireReading::PercentageToNumber(PercentageToNumber::AsIs)
            | WireReading::PercentageToPercentage(PercentageToPercentage::AsIs) => {
                ValueTypeStep::Relabel
            }
            reading => ValueTypeStep::Reading(reading),
        })
    }
}

impl TruthThreshold {
    pub const DEFAULT: TruthThreshold = TruthThreshold(FloatBits(0.5));
    /// The middle of -1 to 1: a signed value is true when positive.
    pub const SIGNED: TruthThreshold = TruthThreshold(FloatBits(0.));
}

/// 1 for true, 0 for false.
pub fn bool_as_number(value: bool) -> f64 {
    if value { 1. } else { 0. }
}

/// A number as a bool: true above `threshold`.
pub fn number_as_bool(number: f64, threshold: TruthThreshold) -> bool {
    number > threshold.0.0
}

/// The range of `value_type`, a percentage of a range; an internal error for any other.
fn percentage_range_of(value_type: ValueType) -> Result<ValueRange> {
    value_type.percentage_range().with_internal_context(|| {
        format!("remapping a {value_type:?}, which is no percentage of a range")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_true_above_the_threshold() {
        assert!(number_as_bool(0.6, TruthThreshold::DEFAULT));
        assert!(!number_as_bool(0.5, TruthThreshold::DEFAULT), "not at it");
        assert!(!number_as_bool(0.4, TruthThreshold::DEFAULT));
        assert!(number_as_bool(0.1, TruthThreshold(FloatBits(0.))));
        assert!(!number_as_bool(-1., TruthThreshold(FloatBits(0.))));
    }

    /// 2.0.0-alpha.1 named it `Luminance` (reports 2026-12-10-92ae910c, 2026-12-10-29b12437).
    #[test]
    fn a_colour_read_by_its_luminance_reads_by_its_lightness() {
        let reading: ColorToNumber = serde_json::from_str(r#""Luminance""#).unwrap();
        assert_eq!(reading, ColorToNumber::Lightness);
    }
}
