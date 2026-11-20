//! What a producer's declared encodings stand for once its inputs are
//! known: the second half of the rule `bound_types` starts, an output
//! declared the same as an input (`Produces::SameAs`) is what that input
//! received. Resolved after expansion, since most producers only exist then.

use crate::{Encoding, MemberPath, Produced, Produces, SlotId, TypeKind};
use utils::{Result, ResultExt};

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
/// a value of `kind` when known, stands for once its producer's `inputs`
/// are known: `None` when only the data says, at runtime. The one reading of
/// what any producer declares - a scene's output, a pass's attachment, a
/// conversion - each followed along the wires into it.
pub fn resolve_produced(
    produces: &Produces,
    kind: Option<&TypeKind>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
) -> Result<Option<Encoding>> {
    Ok(match produces {
        Produces::Fixed(encoding) => Some(*encoding),
        Produces::SameAs(input) => inputs.received(input, path)?,
        Produces::NamedBy(input) => inputs.held(input)?,
        Produces::AtRuntime => None,
        Produces::Color(parts) => {
            let space = resolve_part(&parts.space, path, inputs, Encoding::color_space)?;
            let alpha = resolve_part(&parts.alpha, path, inputs, Encoding::alpha)?;
            let width = resolve_part(&parts.width, path, inputs, Encoding::color_width)?;
            match (kind, space, alpha, width) {
                (Some(kind), Some(space), Some(alpha), Some(width)) => Some(
                    Encoding::color(kind, space, alpha, width)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlphaEncoding, ColorProduces, ColorRange, ColorSpace, ColorWidth, FloatWidth};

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

    /// A colour produced part by part takes each part from where it says:
    /// its space from what an input received, its width fixed.
    #[test]
    fn a_colour_is_resolved_part_by_part() {
        let mut inputs = Known(vec![("image", Encoding::SRGB_U8_STRAIGHT)]);
        let produces = Produces::Color(ColorProduces {
            space: Produced::SameAs(id("image")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            width: Produced::Fixed(ColorWidth::Float {
                width: FloatWidth::F16,
                range: ColorRange::Overshoot,
            }),
        });
        let resolved = resolve_produced(
            &produces,
            Some(&TypeKind::Color),
            &MemberPath::root(),
            &mut inputs,
        )
        .unwrap();
        assert_eq!(
            resolved,
            Some(Encoding::Color {
                width: ColorWidth::Float {
                    width: FloatWidth::F16,
                    range: ColorRange::Overshoot,
                },
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Premultiplied,
            })
        );
        // A part picked at runtime leaves the whole known only then.
        let picked = Produces::Color(ColorProduces {
            space: Produced::NamedBy(id("space")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            width: Produced::Fixed(ColorWidth::Float {
                width: FloatWidth::F16,
                range: ColorRange::Overshoot,
            }),
        });
        assert_eq!(
            resolve_produced(
                &picked,
                Some(&TypeKind::Color),
                &MemberPath::root(),
                &mut inputs
            )
            .unwrap(),
            None
        );
    }
}
