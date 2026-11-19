use crate::{AlphaEncoding, AlphaRemoval, ColorSpace, Encoding, NormalizedWidth, SlotId, TypeKind};
use serde::{Deserialize, Serialize};

/// What an input accepts, best first: the compiler converts what arrives in
/// another encoding to the first one. There is no "any": a new encoding is
/// accepted only where a slot lists it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Accepts {
    /// One of these: a short list of whole encodings, a colour's included.
    List(Vec<Encoding>),
    /// A colour, part by part: every combination of the parts making a valid
    /// colour encoding (`Encoding::color`), the first space, then the first
    /// alpha, then the first width preferred.
    Color(ColorAccepts),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ColorAccepts {
    pub spaces: Part<ColorSpace>,
    pub alphas: Part<AlphaEncoding>,
    pub widths: Part<NormalizedWidth>,
    /// How a colour with alpha loses it when converted to an accepted one
    /// without (`AlphaEncoding::Opaque`). Only `Drop` where `alphas` may
    /// be `Opaque` (`Signature::verify`).
    pub alpha_removal: AlphaRemoval,
}

/// One part of what an input accepts: a list, best first, or what another
/// input of the same interface holds, known only at runtime (a blend's working space).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Part<T> {
    List(Vec<T>),
    NamedBy(SlotId),
}

/// What an output produces.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Produces {
    Fixed(Encoding),
    /// What the input named received, after the conversion the compiler
    /// inserted in front of it.
    SameAs(SlotId),
    /// What the input named holds: a whole encoding.
    NamedBy(SlotId),
    /// Known only from the data, which carries it (a file loaded).
    AtRuntime,
    /// A colour, part by part.
    Color(ColorProduces),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ColorProduces {
    pub space: Produced<ColorSpace>,
    pub alpha: Produced<AlphaEncoding>,
    pub width: Produced<NormalizedWidth>,
}

/// One part of what an output produces.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Produced<T> {
    Fixed(T),
    SameAs(SlotId),
    NamedBy(SlotId),
    AtRuntime,
}

/// What a value arriving at an input needs.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EncodingConversion {
    /// It is accepted as it is.
    Accepted,
    /// It is converted to this encoding, the best accepted.
    To(Encoding),
    /// What arrives, or what is accepted, is known only at runtime: a
    /// conversion checks it then, and passes it through on a match.
    AtRuntime,
}

impl Accepts {
    pub fn only(encoding: Encoding) -> Self {
        Accepts::List(vec![encoding])
    }

    /// How a colour with alpha loses it when converted to an accepted one
    /// without: a list's always composites over black.
    pub fn alpha_removal(&self) -> AlphaRemoval {
        match self {
            Accepts::List(_) => AlphaRemoval::default(),
            Accepts::Color(colors) => colors.alpha_removal,
        }
    }

    /// The encodings it accepts for `kind`, best first; `None` when a part is
    /// another input's, known only at runtime.
    pub fn listed(&self, kind: &TypeKind) -> Option<Vec<Encoding>> {
        let colors = match self {
            Accepts::List(list) => return Some(list.clone()),
            Accepts::Color(colors) => colors,
        };
        let (Part::List(spaces), Part::List(alphas), Part::List(widths)) =
            (&colors.spaces, &colors.alphas, &colors.widths)
        else {
            return None;
        };
        let mut listed = Vec::new();
        for &space in spaces {
            for &alpha in alphas {
                for &width in widths {
                    if let Ok(encoding) = Encoding::color(kind, space, alpha, width) {
                        listed.push(encoding);
                    }
                }
            }
        }
        Some(listed)
    }

    /// What a value of `kind` arriving `incoming` - `None` when known only at
    /// runtime - needs.
    pub fn conversion(&self, kind: &TypeKind, incoming: Option<&Encoding>) -> EncodingConversion {
        let (Some(listed), Some(incoming)) = (self.listed(kind), incoming) else {
            return EncodingConversion::AtRuntime;
        };
        if listed.iter().any(|accepted| incoming.holds_as(accepted)) {
            return EncodingConversion::Accepted;
        }
        match listed.first() {
            Some(best) => EncodingConversion::To(*best),
            // A contract accepting nothing fails its verification, so this is
            // never reached by a verified one.
            None => EncodingConversion::AtRuntime,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FloatWidth;

    fn color_accepts(
        spaces: Vec<ColorSpace>,
        alphas: Vec<AlphaEncoding>,
        widths: Vec<NormalizedWidth>,
    ) -> Accepts {
        Accepts::Color(ColorAccepts {
            spaces: Part::List(spaces),
            alphas: Part::List(alphas),
            widths: Part::List(widths),
            alpha_removal: AlphaRemoval::default(),
        })
    }

    fn sdr(space: ColorSpace, alpha: AlphaEncoding, width: NormalizedWidth) -> Encoding {
        Encoding::SdrColor {
            width,
            space,
            alpha,
        }
    }

    /// What arrives accepted passes; anything else is converted to the first
    /// combination, which skips what can't hold a colour faithfully.
    #[test]
    fn an_input_converts_to_its_first_valid_combination() {
        let accepts = color_accepts(
            vec![ColorSpace::LinearSrgb, ColorSpace::Srgb],
            vec![AlphaEncoding::Premultiplied],
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
        );
        let linear_f16 = sdr(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            NormalizedWidth::F16,
        );
        let srgb_u8_straight = sdr(
            ColorSpace::Srgb,
            AlphaEncoding::Straight,
            NormalizedWidth::U8,
        );
        assert_eq!(
            accepts.conversion(&TypeKind::SdrColor, Some(&linear_f16)),
            EncodingConversion::Accepted
        );
        // Linear in 8 bits is skipped: it would band.
        assert_eq!(
            accepts.conversion(&TypeKind::SdrColor, Some(&srgb_u8_straight)),
            EncodingConversion::To(linear_f16)
        );
    }

    /// An SDR colour in a float width is a colour of any range bit for bit:
    /// it needs no conversion where its `Color` twin is accepted.
    #[test]
    fn an_sdr_colour_is_accepted_as_its_color_twin() {
        let accepts = color_accepts(
            vec![ColorSpace::LinearSrgb],
            vec![AlphaEncoding::Premultiplied],
            vec![NormalizedWidth::F16],
        );
        let arriving = sdr(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            NormalizedWidth::F16,
        );
        assert_eq!(
            accepts.conversion(&TypeKind::Color, Some(&arriving)),
            EncodingConversion::Accepted
        );
        let unorm = sdr(
            ColorSpace::Srgb,
            AlphaEncoding::Premultiplied,
            NormalizedWidth::U8,
        );
        assert_ne!(
            accepts.conversion(&TypeKind::Color, Some(&unorm)),
            EncodingConversion::Accepted
        );
    }

    /// What is known only at runtime, arriving or accepted, is checked then.
    #[test]
    fn a_runtime_encoding_is_checked_at_runtime() {
        let accepts = Accepts::only(Encoding::Number(FloatWidth::F32));
        assert_eq!(
            accepts.conversion(&TypeKind::Number, None),
            EncodingConversion::AtRuntime
        );
        let from_slot = Accepts::Color(ColorAccepts {
            spaces: Part::NamedBy(SlotId::new("space").unwrap()),
            alphas: Part::List(vec![AlphaEncoding::Straight]),
            widths: Part::List(vec![NormalizedWidth::F32]),
            alpha_removal: AlphaRemoval::default(),
        });
        let incoming = sdr(
            ColorSpace::Srgb,
            AlphaEncoding::Straight,
            NormalizedWidth::F32,
        );
        assert_eq!(
            from_slot.conversion(&TypeKind::SdrColor, Some(&incoming)),
            EncodingConversion::AtRuntime
        );
    }
}
