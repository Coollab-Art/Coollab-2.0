//! What a producer's declared encodings stand for once its inputs are
//! known: the second half of the rule `bound_types` starts, an output
//! declared the same as an input (`ProducedEncoding::SameAs`) is what that input
//! received. Resolved after expansion, since most producers only exist then.

use crate::{Format, Held, MemberPath, ProducedEncoding, SlotId, Stored};
use utils::{Result, ResultExt};

/// The inputs of a producer whose declared encodings [`resolve_produced`]
/// reads, as the wires into them make them.
pub trait ProducerInputs {
    /// What the input `input` received at `path`, after the conversion in front of it; `None`
    /// when known only at runtime.
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Held>>;

    /// The stored description the input `input` holds as its value (a conversion's target);
    /// `None` when known only at runtime.
    fn held(&mut self, input: &SlotId) -> Result<Option<Stored>>;
}

/// What `encoding`, declared for the part at `path` of an output storing its data in `format`
/// where it fixes one, stands for once its producer's `inputs` are known: `None` when only the
/// data says, at runtime. The one reading of what any producer declares - a scene's output, a
/// pass's attachment, a conversion - each followed along the wires into it.
pub fn resolve_produced(
    encoding: &ProducedEncoding,
    format: Option<&Format>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
) -> Result<Option<Held>> {
    Ok(match encoding {
        ProducedEncoding::Fixed(encoding) => Some(match format {
            Some(format) => Held::Stored(
                Stored::new(*encoding, *format)
                    .internal_context("resolving an output of a fixed encoding and format")?,
            ),
            None => Held::Value(*encoding),
        }),
        ProducedEncoding::SameAs(input) => inputs.received(input, path)?,
        ProducedEncoding::NamedBy(input) => inputs.held(input)?.map(Held::Stored),
        ProducedEncoding::AtRuntime => None,
        ProducedEncoding::Join(joined) => {
            let received = (joined.iter())
                .map(|input| {
                    Ok(inputs
                        .received(input, path)?
                        .and_then(|held| held.stored()))
                })
                .collect::<Result<Option<Vec<_>>>>()?;
            let Some(received) = received else {
                return Ok(None);
            };
            Some(Held::Stored(
                Stored::join(received)
                    .internal_context("resolving an output joining its inputs' encodings")?,
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlphaEncoding, ColorRange, Encoding, Transfer};

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    /// Inputs answering from a table: what each received, and what each
    /// holds.
    struct Known(Vec<(&'static str, Stored)>);

    impl ProducerInputs for Known {
        fn received(&mut self, input: &SlotId, _: &MemberPath) -> Result<Option<Held>> {
            Ok(self.find(input).map(Held::Stored))
        }
        fn held(&mut self, input: &SlotId) -> Result<Option<Stored>> {
            Ok(self.find(input))
        }
    }

    impl Known {
        fn find(&self, input: &SlotId) -> Option<Stored> {
            self.0
                .iter()
                .find_map(|(name, stored)| (*name == input.as_str()).then_some(*stored))
        }
    }

    /// An output joining its inputs is their join once each is known, and
    /// known only at runtime while any is.
    #[test]
    fn a_join_is_known_once_every_input_it_joins_is() {
        let overshoot = Stored::new(
            Encoding::Color {
                transfer: Transfer::Srgb,
                alpha: AlphaEncoding::Straight,
                range: ColorRange::Overshoot,
            },
            Format::F16,
        )
        .unwrap();
        let produces = ProducedEncoding::Join(vec![id("image"), id("mask")]);
        let resolve = |known: Vec<(&'static str, Stored)>| {
            resolve_produced(&produces, None, &MemberPath::root(), &mut Known(known)).unwrap()
        };
        assert_eq!(
            resolve(vec![("image", Stored::SRGB_U8_STRAIGHT), ("mask", overshoot)]),
            Some(Held::Stored(overshoot))
        );
        assert_eq!(resolve(vec![("image", Stored::SRGB_U8_STRAIGHT)]), None);
    }

    /// A fixed encoding is a stored description where the output fixes its format, a value's
    /// encoding where it stores nothing.
    #[test]
    fn a_fixed_encoding_is_stored_where_its_format_is_fixed() {
        let resolve = |format: Option<&Format>| {
            resolve_produced(
                &ProducedEncoding::Fixed(Encoding::Number),
                format,
                &MemberPath::root(),
                &mut Known(Vec::new()),
            )
            .unwrap()
        };
        assert_eq!(resolve(None), Some(Held::Value(Encoding::Number)));
        assert_eq!(
            resolve(Some(&Format::F32)),
            Some(Held::Stored(Stored::new(Encoding::Number, Format::F32).unwrap()))
        );
        assert!(
            resolve_produced(
                &ProducedEncoding::Fixed(Encoding::Number),
                Some(&Format::I32),
                &MemberPath::root(),
                &mut Known(Vec::new()),
            )
            .is_err()
        );
    }
}
