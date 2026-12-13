mod fit;
mod offer;
mod reading;
mod value_type_step;

pub use fit::*;
pub use offer::*;
pub use reading::*;
pub use value_type_step::*;

use crate::ResolutionSource;
use serde::{Deserialize, Serialize};

/// The conversion chosen on a wire: what it does to what it carries, beyond
/// passing it on, in the parts its [`Offer`] offers, each carrying only its
/// own choices, so an invalid pair can't be written. Applied in order: the ValueType conversion,
/// the fit - and for a function read as stored data, the bake, at its resolution. A colour losing
/// its alpha loses it as the input it goes into declares (`Offer::alpha_removal`): the choice
/// earlier releases stored on a wire is read and ignored. See `264-Wire Conversions.md` and
/// `357-Alpha Forwarding.md`.
#[derive(
    Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Conversion {
    /// Present when its offer reads one ValueType as another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_reading: Option<WireReading>,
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

    /// The alpha removal earlier releases stored on a wire, in any of its shapes, is read and
    /// ignored: a wire now forwards alpha, or its reader removes it as it declares.
    #[test]
    fn a_wire_alpha_choice_of_an_earlier_release_is_read_and_ignored() {
        for alpha in [
            r#""Drop""#,
            r#"{"CompositeOver":{"red":1.0,"green":1.0,"blue":1.0}}"#,
            r#"{"CompositeOver":{"red":0.0,"green":0.0,"blue":0.0}}"#,
        ] {
            let json = format!(r#"{{"alpha":{alpha},"fit":"Clamp"}}"#);
            let read = serde_json::from_str::<Conversion>(&json).unwrap();
            assert_eq!(
                read,
                Conversion {
                    fit: Some(Fit::Clamp),
                    ..Conversion::default()
                },
                "{json}"
            );
        }
    }
}
