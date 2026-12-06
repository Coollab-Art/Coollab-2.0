mod fit;
mod offer;
mod reading;
mod value_type_step;

pub use fit::*;
pub use offer::*;
pub use reading::*;
pub use value_type_step::*;

use crate::{AlphaRemoval, ResolutionSource};
use serde::{Deserialize, Serialize};

/// The conversion chosen on a wire: what it does to what it carries, beyond
/// passing it on, in the parts its [`Offer`] offers, each carrying only its
/// own choices, so an invalid pair can't be written. Applied in order: the
/// alpha step, the ValueType conversion, the fit - and for a function read as stored data, the
/// bake, at its resolution. See `264-Wire Conversions.md`.
#[derive(
    Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Conversion {
    /// Present when its offer reads one ValueType as another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_reading: Option<WireReading>,
    /// How a colour with alpha loses it, where it does: `None` for the way
    /// the input it goes into removes it (`Offer::alpha_removal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaRemoval>,
    /// Present when what arrives can leave what its offer fits it into ([`FitTarget`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    /// Where the resolution a function is baked at for its input comes from, where the input's
    /// own source falls back ([`ResolutionOffer`]): `None` for that source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<ResolutionSource>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wire's conversion is saved in a project: its form must not move.
    #[test]
    fn a_conversion_reads_back_as_it_was_written() {
        let conversion = Conversion {
            wire_reading: Some(WireReading::DurationToNumber(TimeUnit::Beats(
                Tempo::DEFAULT,
            ))),
            alpha: Some(AlphaRemoval::Drop),
            fit: Some(Fit::Remap(ValueRange::new(2., 5.))),
            resolution: Some(ResolutionSource::FromInput(
                crate::SlotId::new("size").unwrap(),
            )),
        };
        let json = serde_json::to_string(&conversion).unwrap();
        assert_eq!(
            serde_json::from_str::<Conversion>(&json).unwrap(),
            conversion
        );
        assert_eq!(
            serde_json::from_str::<Conversion>(r#"{"fit":{"Remap":{"min":2.0,"max":5.0}}}"#)
                .unwrap()
                .fit,
            Some(Fit::Remap(ValueRange::new(2., 5.))),
            "a range is two plain numbers"
        );
        assert_eq!(
            serde_json::from_str::<Conversion>("{}").unwrap(),
            Conversion::default()
        );
    }
}
