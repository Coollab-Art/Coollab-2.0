//! What a producer's declared encodings stand for once its inputs are
//! known: the second half of the rule `bound_types` starts, an output
//! declared the same as an input (`ProducedEncoding::SameAs`) is what that input
//! received. Resolved after expansion, since most producers only exist then.

use crate::{Held, MemberPath, ProducedEncoding, SlotId, Stored};
use utils::{Result, ResultExt, internal_error};

/// The inputs of a producer whose declared encodings [`resolve_produced`]
/// reads, as the wires into them make them.
pub trait ProducerInputs {
    /// What the input `input` received at `path`, after the conversion in front of it; `None`
    /// when known only at runtime.
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Held>>;

    /// The stored description the input `input` holds as its value (a conversion's target);
    /// `None` when known only at runtime.
    fn stored_value_of(&mut self, input: &SlotId) -> Result<Option<Stored>>;
}

/// What `encoding`, declared for the part at `path` of an output, stands for once its
/// producer's `inputs` are known: `None` when only the data says, at runtime. The one reading of
/// what any producer declares - a scene's output, a pass's attachment, a conversion - each
/// followed along the wires into it.
pub fn resolve_produced(
    encoding: &ProducedEncoding,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
) -> Result<Option<Held>> {
    Ok(match encoding {
        ProducedEncoding::Fixed(held) => Some(*held),
        ProducedEncoding::SameAs(input) => inputs.received(input, path)?,
        ProducedEncoding::NamedBy(input) => inputs.stored_value_of(input)?.map(Held::Stored),
        ProducedEncoding::AtRuntime => None,
        ProducedEncoding::Join(joined) => {
            let mut received = Vec::new();
            for input in joined {
                match inputs.received(input, path)? {
                    None => return Ok(None),
                    Some(Held::Stored(stored)) => received.push(stored),
                    Some(Held::Value(encoding)) => {
                        return Err(internal_error!(
                            "joining what `{input}` received, a single value of {encoding:?}: only images join"
                        ));
                    }
                }
            }
            Some(Held::Stored(Stored::join(received).internal_context(
                "resolving an output joining its inputs' encodings",
            )?))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlphaEncoding, ColorRange, ColorSpace, Encoding, Format};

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
        fn stored_value_of(&mut self, input: &SlotId) -> Result<Option<Stored>> {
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
            Encoding::color(
                ColorSpace::Srgb {
                    range: ColorRange::Overshoot,
                },
                AlphaEncoding::Straight,
            ),
            Format::F16,
        )
        .unwrap();
        let produces = ProducedEncoding::Join(vec![id("image"), id("mask")]);
        let resolve = |known: Vec<(&'static str, Stored)>| {
            resolve_produced(&produces, &MemberPath::root(), &mut Known(known)).unwrap()
        };
        assert_eq!(
            resolve(vec![
                ("image", Stored::SRGB_U8_STRAIGHT),
                ("mask", overshoot)
            ]),
            Some(Held::Stored(overshoot))
        );
        assert_eq!(resolve(vec![("image", Stored::SRGB_U8_STRAIGHT)]), None);
    }
}
