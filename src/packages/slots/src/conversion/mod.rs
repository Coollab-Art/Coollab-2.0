mod fit;
mod legacy;
mod offer;
mod reading;
mod route;
mod value_type_step;

pub use fit::*;
pub use offer::*;
pub use reading::*;
pub use route::*;
pub use value_type_step::*;

use crate::ResolutionSource;
use serde::{Deserialize, Serialize};

/// The conversion chosen on a wire: what it does to what it carries, beyond
/// passing it on, in the parts its [`Offer`] offers, each carrying only its own choices; a part
/// of a kind the offer does not take, a half of another reading, it refuses
/// ([`Offer::admits`]). Applied in order: the ValueType conversion,
/// the fit - and for a function read as stored data, the bake, at its resolution. A colour losing
/// its alpha loses it as the input it goes into declares (`Offer::alpha_removal`): the choice
/// earlier releases stored on a wire is read and ignored. Each part `None` is its offer's default,
/// or nothing where it offers none. Reads also the `wire_reading` earlier releases stored, never
/// writing it (`legacy.rs`). See `264-Wire Conversions.md`, `357-Alpha Forwarding.md` and
/// `367-Conversion Routes.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Conversion {
    /// How what arrives is read as a plain type ([`Route::read_out`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_out: Option<ReadOut>,
    /// How the plain type is read as the input's ValueType ([`Route::read_in`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_in: Option<ReadIn>,
    /// Present when what arrives can leave what its offer fits it into ([`FitTarget`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    /// Where the resolution a function is baked at for its input comes from, where the input's
    /// own source falls back ([`ResolutionOffer`]): `None` for that source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<ResolutionSource>,
}

impl<'de> Deserialize<'de> for Conversion {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        legacy::StoredConversion::deserialize(deserializer).map(Conversion::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorSpaceId, SlotId};

    /// A wire's conversion is saved in a project: its form must not move.
    #[test]
    fn a_conversion_reads_back_as_it_was_written() {
        let conversion = Conversion {
            read_out: Some(ReadOut::InTimeUnit(TimeUnit::Beats(Tempo::DEFAULT))),
            read_in: Some(ReadIn::Channels(ColorSpaceId::Oklab)),
            fit: Some(Fit::Remap(ValueRange::new(2., 5.))),
            resolution: Some(ResolutionSource::FromInput(SlotId::new("size").unwrap())),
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
