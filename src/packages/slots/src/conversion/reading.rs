use super::ValueRange;
use serde::{Deserialize, Serialize};
use utils::FloatBits;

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
    /// 0.7 stays 0.7. The default into what is no percentage of a range, where the wire stores
    /// nothing: connecting one into an input showing a range with both ends stores a remap onto
    /// it ([`Offer::choice_on_plugging`](super::Offer::choice_on_plugging)).
    #[default]
    AsIs,
    /// The percentage's range ([`ValueType::percentage_range`](crate::ValueType::percentage_range))
    /// mapped onto a range the wire owns: by default the other percentage's, into one.
    Remap(ValueRange),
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

impl Rounding {
    /// `number` rounded to a whole number, as a float: a half always up (2.5 to 3, -2.5 to -2).
    pub fn applied(self, number: f64) -> f64 {
        match self {
            Rounding::Round => (number + 0.5).floor(),
            Rounding::Floor => number.floor(),
            Rounding::Ceil => number.ceil(),
        }
    }

    /// The WGSL rounding `expression` as `applied` does; never WGSL's `round`, which rounds a half
    /// to the even one.
    pub fn wgsl_applied_to(self, expression: &str) -> String {
        match self {
            Rounding::Round => format!("floor(({expression}) + 0.5)"),
            Rounding::Floor => format!("floor({expression})"),
            Rounding::Ceil => format!("ceil({expression})"),
        }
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

impl Tempo {
    /// What a wire reading beats starts at.
    pub const DEFAULT: Tempo = Tempo(FloatBits(120.));

    pub fn in_bpm(self) -> f64 {
        self.0.0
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_rounds_up_whatever_its_sign() {
        assert_eq!(Rounding::Round.applied(2.5), 3.);
        assert_eq!(Rounding::Round.applied(0.5), 1.);
        assert_eq!(Rounding::Round.applied(-2.5), -2.);
        assert_eq!(Rounding::Round.applied(-2.6), -3.);
    }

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
