//! The shapes of a wire's [`Conversion`] earlier releases stored, read into the current one and
//! never written: a project's history keeps them for good (`guidelines/GENERAL.md`). See
//! `367-Conversion Routes.md`.

use super::{
    ColorToNumber, Conversion, Fit, FrequencyUnit, PercentageToNumber, RadianceToColor, ReadIn,
    ReadOut, Rounding, TimeUnit, TruthThreshold,
};
use crate::{AngleUnit, ResolutionSource};
use serde::Deserialize;

/// A [`Conversion`] as any release stored it.
#[derive(Deserialize)]
pub(super) struct StoredConversion {
    #[serde(default)]
    read_out: Option<ReadOut>,
    #[serde(default)]
    read_in: Option<ReadIn>,
    /// One reading per pair of ValueTypes, up to document format 11 (`DOCUMENT_FORMAT`).
    #[serde(default)]
    wire_reading: Option<WireReading>,
    #[serde(default)]
    fit: Option<Fit>,
    #[serde(default)]
    resolution: Option<ResolutionSource>,
}

/// A value of one ValueType read as another, one variant per pair.
#[derive(Deserialize)]
enum WireReading {
    NumberToInteger(Rounding),
    PercentageToNumber(PercentageToNumber),
    PercentageToPercentage(PercentageToPercentage),
    RadianceToColor(RadianceToColor),
    ColorToNumber(ColorToNumber),
    DurationToNumber(TimeUnit),
    NumberToDuration(TimeUnit),
    TimePointToNumber(TimeUnit),
    NumberToAngle(AngleUnit),
    FrequencyToNumber(FrequencyUnit),
    Size2DToImageSize(Rounding),
    BoolToNumber,
    NumberToBool(TruthThreshold),
}

#[derive(Deserialize)]
enum PercentageToPercentage {
    /// Onto the other's range: the default of a percentage read as the other.
    Remap,
    AsIs,
}

impl From<StoredConversion> for Conversion {
    fn from(stored: StoredConversion) -> Self {
        let (read_out, read_in) = match stored.wire_reading {
            Some(reading) => halves_of(reading),
            None => (None, None),
        };
        Conversion {
            read_out: stored.read_out.or(read_out),
            read_in: stored.read_in.or(read_in),
            fit: stored.fit,
            resolution: stored.resolution,
        }
    }
}

/// The halves of a route `reading` chose, each `None` where it chose the default.
fn halves_of(reading: WireReading) -> (Option<ReadOut>, Option<ReadIn>) {
    match reading {
        WireReading::NumberToInteger(rounding) | WireReading::Size2DToImageSize(rounding) => {
            (None, Some(ReadIn::Rounded(rounding)))
        }
        WireReading::PercentageToNumber(reading) => (Some(ReadOut::OfRange(reading)), None),
        WireReading::PercentageToPercentage(PercentageToPercentage::Remap)
        | WireReading::BoolToNumber => (None, None),
        WireReading::PercentageToPercentage(PercentageToPercentage::AsIs) => {
            (Some(ReadOut::OfRange(PercentageToNumber::AsIs)), None)
        }
        WireReading::RadianceToColor(reading) => (None, Some(ReadIn::ShownAsColor(reading))),
        WireReading::ColorToNumber(reading) => (Some(ReadOut::ColorAsNumber(reading)), None),
        WireReading::DurationToNumber(unit) | WireReading::TimePointToNumber(unit) => {
            (Some(ReadOut::InTimeUnit(unit)), None)
        }
        WireReading::NumberToDuration(unit) => (None, Some(ReadIn::InTimeUnit(unit))),
        WireReading::NumberToAngle(unit) => (None, Some(ReadIn::InAngleUnit(unit))),
        WireReading::FrequencyToNumber(unit) => (Some(ReadOut::InFrequencyUnit(unit)), None),
        WireReading::NumberToBool(threshold) => (None, Some(ReadIn::AboveThreshold(threshold))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tempo, ValueRange};
    use utils::FloatBits;

    fn read(wire_reading: &str) -> (Option<ReadOut>, Option<ReadIn>) {
        let json = format!(r#"{{"wire_reading":{wire_reading},"fit":"Clamp"}}"#);
        let conversion = serde_json::from_str::<Conversion>(&json).unwrap();
        assert_eq!(conversion.fit, Some(Fit::Clamp), "{json}");
        (conversion.read_out, conversion.read_in)
    }

    /// Every reading an earlier release stored reads as the halves choosing what it chose.
    #[test]
    fn a_wire_reading_of_an_earlier_release_reads_as_its_halves() {
        let beats = TimeUnit::Beats(Tempo(FloatBits(90.)));
        for (stored, halves) in [
            (
                r#"{"NumberToInteger":"Floor"}"#,
                (None, Some(ReadIn::Rounded(Rounding::Floor))),
            ),
            (
                r#"{"Size2DToImageSize":"Ceil"}"#,
                (None, Some(ReadIn::Rounded(Rounding::Ceil))),
            ),
            (
                r#"{"PercentageToNumber":{"Remap":{"min":2.0,"max":5.0}}}"#,
                (
                    Some(ReadOut::OfRange(PercentageToNumber::Remap(
                        ValueRange::new(2., 5.),
                    ))),
                    None,
                ),
            ),
            (r#"{"PercentageToPercentage":"Remap"}"#, (None, None)),
            (
                r#"{"PercentageToPercentage":"AsIs"}"#,
                (Some(ReadOut::OfRange(PercentageToNumber::AsIs)), None),
            ),
            (
                r#"{"RadianceToColor":"Clamp"}"#,
                (None, Some(ReadIn::ShownAsColor(RadianceToColor::Clamp))),
            ),
            (
                r#"{"ColorToNumber":"Luminance"}"#,
                (Some(ReadOut::ColorAsNumber(ColorToNumber::Lightness)), None),
            ),
            (
                r#"{"DurationToNumber":{"Beats":90.0}}"#,
                (Some(ReadOut::InTimeUnit(beats)), None),
            ),
            (
                r#"{"TimePointToNumber":"Minutes"}"#,
                (Some(ReadOut::InTimeUnit(TimeUnit::Minutes)), None),
            ),
            (
                r#"{"NumberToDuration":"Milliseconds"}"#,
                (None, Some(ReadIn::InTimeUnit(TimeUnit::Milliseconds))),
            ),
            (
                r#"{"NumberToAngle":"Degrees"}"#,
                (None, Some(ReadIn::InAngleUnit(AngleUnit::Degrees))),
            ),
            (
                r#"{"FrequencyToNumber":"Bpm"}"#,
                (Some(ReadOut::InFrequencyUnit(FrequencyUnit::Bpm)), None),
            ),
            (r#""BoolToNumber""#, (None, None)),
            (
                r#"{"NumberToBool":0.25}"#,
                (
                    None,
                    Some(ReadIn::AboveThreshold(TruthThreshold(FloatBits(0.25)))),
                ),
            ),
        ] {
            assert_eq!(read(stored), halves, "{stored}");
        }
    }
}
