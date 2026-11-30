//! What a producer's declared encodings stand for once its inputs are
//! known: the second half of the rule `bound_types` starts, an output
//! declared the same as an input (`Produces::SameAs`) is what that input
//! received. Resolved after expansion, since most producers only exist then.

use crate::{
    AlphaEncoding, ColorSpace, ColorStorage, Encoding, MemberPath, Produced, Produces,
    RadianceUnit, SlotId, ValueType,
};
use utils::{Result, ResultExt, internal_error};

/// The inputs of a producer whose declared encodings [`resolve_produced`]
/// reads, as the wires into them make them.
pub trait ProducerInputs {
    /// The encoding the input `input` received at `path`, after the
    /// conversion in front of it; `None` when known only at runtime.
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Encoding>>;

    /// The encoding the input `input` holds as its value (a conversion's
    /// target); `None` when known only at runtime.
    fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>>;
}

/// The encoding `produces`, declared for the part at `path` of an output,
/// a value of `value_type` when known, stands for once its producer's `inputs`
/// are known: `None` when only the data says, at runtime. The one reading of
/// what any producer declares - a scene's output, a pass's attachment, a
/// conversion - each followed along the wires into it.
pub fn resolve_produced(
    produces: &Produces,
    value_type: Option<&ValueType>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
) -> Result<Option<Encoding>> {
    Ok(match produces {
        Produces::Fixed(encoding) => Some(*encoding),
        Produces::SameAs(input) => inputs.received(input, path)?,
        Produces::NamedBy(input) => inputs.held(input)?,
        Produces::AtRuntime => None,
        Produces::Join(joined) => {
            let received = (joined.iter())
                .map(|input| inputs.received(input, path))
                .collect::<Result<Option<Vec<_>>>>()?;
            let Some(received) = received else {
                return Ok(None);
            };
            Some(
                Encoding::join(received)
                    .internal_context("resolving an output joining its inputs' encodings")?,
            )
        }
        Produces::Color(parts) => {
            let space = resolve_part(&parts.space, path, inputs, Encoding::color_space)?;
            let alpha = resolve_part(&parts.alpha, path, inputs, Encoding::alpha)?;
            let storage = resolve_part(&parts.storage, path, inputs, Encoding::color_storage)?;
            match (value_type, space, alpha, storage) {
                (Some(value_type), Some(space), Some(alpha), Some(storage)) => Some(
                    color_of_value_type(value_type, space, alpha, storage)
                        .internal_context("resolving a colour produced part by part")?,
                ),
                _ => None,
            }
        }
    })
}

/// One part of a colour's encoding, as [`resolve_produced`] resolves it. A
/// part an input names holds a value (a space picked at runtime): it is
/// known only then.
fn resolve_part<T: Copy>(
    produced: &Produced<T>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
    part_of: impl Fn(&Encoding) -> Option<T>,
) -> Result<Option<T>> {
    Ok(match produced {
        Produced::Fixed(part) => Some(*part),
        Produced::SameAs(input) => inputs
            .received(input, path)?
            .and_then(|encoding| part_of(&encoding)),
        Produced::NamedBy(_) | Produced::AtRuntime => None,
    })
}

/// A colour of `value_type` from its parts: a `Color` as given, `Radiance` only
/// in linear light and a float width, relative to the reference white.
fn color_of_value_type(
    value_type: &ValueType,
    space: ColorSpace,
    alpha: AlphaEncoding,
    storage: ColorStorage,
) -> Result<Encoding> {
    match value_type {
        ValueType::Color => Encoding::color(space, alpha, storage),
        ValueType::Radiance => match (space, storage) {
            (ColorSpace::LinearSrgb, ColorStorage::Float { width, .. }) => {
                Ok(Encoding::radiance(width, RadianceUnit::Relative, alpha))
            }
            _ => Err(internal_error!(
                "`Radiance` is linear in a float width, never {space:?} in {storage:?}"
            )),
        },
        value_type => Err(internal_error!("a {value_type:?} is not a colour")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlphaEncoding, ColorProduces, ColorRange, ColorSpace, ColorStorage, FloatWidth};

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    /// Inputs answering from a table: what each received, and what each
    /// holds.
    struct Known(Vec<(&'static str, Encoding)>);

    impl ProducerInputs for Known {
        fn received(&mut self, input: &SlotId, _: &MemberPath) -> Result<Option<Encoding>> {
            Ok(self.find(input))
        }
        fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>> {
            Ok(self.find(input))
        }
    }

    impl Known {
        fn find(&self, input: &SlotId) -> Option<Encoding> {
            self.0
                .iter()
                .find_map(|(name, encoding)| (*name == input.as_str()).then_some(*encoding))
        }
    }

    /// An output joining its inputs is their join once each is known, and
    /// known only at runtime while any is.
    #[test]
    fn a_join_is_known_once_every_input_it_joins_is() {
        let overshoot = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
            space: ColorSpace::Srgb,
            alpha: AlphaEncoding::Straight,
        };
        let produces = Produces::Join(vec![id("image"), id("mask")]);
        let resolve = |known: Vec<(&'static str, Encoding)>| {
            resolve_produced(
                &produces,
                Some(&ValueType::Color),
                &MemberPath::root(),
                &mut Known(known),
            )
            .unwrap()
        };
        assert_eq!(
            resolve(vec![
                ("image", Encoding::SRGB_U8_STRAIGHT),
                ("mask", overshoot)
            ]),
            Some(overshoot)
        );
        assert_eq!(resolve(vec![("image", Encoding::SRGB_U8_STRAIGHT)]), None);
    }

    /// A colour produced part by part takes each part from where it says:
    /// its space from what an input received, its width fixed.
    #[test]
    fn a_colour_is_resolved_part_by_part() {
        let mut inputs = Known(vec![("image", Encoding::SRGB_U8_STRAIGHT)]);
        let produces = Produces::Color(ColorProduces {
            space: Produced::SameAs(id("image")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            storage: Produced::Fixed(ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot)),
        });
        let resolved = resolve_produced(
            &produces,
            Some(&ValueType::Color),
            &MemberPath::root(),
            &mut inputs,
        )
        .unwrap();
        assert_eq!(
            resolved,
            Some(Encoding::Color {
                storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Premultiplied,
            })
        );
        // A part picked at runtime leaves the whole known only then.
        let picked = Produces::Color(ColorProduces {
            space: Produced::NamedBy(id("space")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            storage: Produced::Fixed(ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot)),
        });
        assert_eq!(
            resolve_produced(
                &picked,
                Some(&ValueType::Color),
                &MemberPath::root(),
                &mut inputs
            )
            .unwrap(),
            None
        );
    }
}
