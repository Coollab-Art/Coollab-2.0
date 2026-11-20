use crate::{
    AlphaEncoding, AlphaRemoval, ColorRange, ColorSpace, ColorWidth, Encoding, NormalizedWidth,
    SlotId, TypeKind,
};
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
    /// Which display colours its float widths hold.
    pub range: AcceptedRange,
    /// How a colour with alpha loses it when converted to an accepted one
    /// without (`AlphaEncoding::Opaque`). Only `Drop` where `alphas` may
    /// be `Opaque` (`Signature::verify`).
    pub alpha_removal: AlphaRemoval,
}

/// Which display colours an input reads: an overshoot kept in a float
/// width, or [0, 1] only, saying why.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AcceptedRange {
    Overshoot,
    InRange(InRange),
}

/// Why an input reads display colours in [0, 1] only, which decides whether
/// the compiler's clamp of an overshoot is worth a warning
/// (`271-Color and Radiance.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum InRange {
    /// Its effect needs [0, 1] (an invert, a LUT): the clamp is what it asks.
    Required,
    /// A sink showing or saving what it reads (an 8-bit window, a PNG): the
    /// clamp is what it shows.
    Display,
    /// Only its storage holds [0, 1] (an 8-bit pass): the clamp loses what
    /// an overshoot held, which the compiler warns of.
    Storage,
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
    pub width: Produced<ColorWidth>,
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
        let range = match colors.range {
            AcceptedRange::Overshoot => ColorRange::Overshoot,
            AcceptedRange::InRange(_) => ColorRange::InRange,
        };
        let mut listed = Vec::new();
        for &space in spaces {
            for &alpha in alphas {
                for &width in widths {
                    let width = ColorWidth::new(width, range);
                    if let Ok(encoding) = Encoding::color(kind, space, alpha, width) {
                        listed.push(encoding);
                    }
                }
            }
        }
        Some(listed)
    }

    /// Why it reads display colours in [0, 1] only, when every encoding it
    /// accepts for `kind` holds no more: as it says, else by its storage
    /// alone (an 8-bit width, a list of them). `None` when it keeps an
    /// overshoot, or when what it accepts is known only at runtime.
    pub fn in_range(&self, kind: &TypeKind) -> Option<InRange> {
        let listed = self.listed(kind)?;
        if listed.is_empty() || !listed.iter().all(Encoding::is_in_range) {
            return None;
        }
        Some(match self {
            Accepts::Color(ColorAccepts {
                range: AcceptedRange::InRange(why),
                ..
            }) => *why,
            Accepts::Color(_) | Accepts::List(_) => InRange::Storage,
        })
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
        range: AcceptedRange,
    ) -> Accepts {
        Accepts::Color(ColorAccepts {
            spaces: Part::List(spaces),
            alphas: Part::List(alphas),
            widths: Part::List(widths),
            range,
            alpha_removal: AlphaRemoval::default(),
        })
    }

    fn color(space: ColorSpace, alpha: AlphaEncoding, width: ColorWidth) -> Encoding {
        Encoding::Color {
            width,
            space,
            alpha,
        }
    }

    fn float(width: FloatWidth, range: ColorRange) -> ColorWidth {
        ColorWidth::Float { width, range }
    }

    /// What arrives accepted passes; anything else is converted to the first
    /// combination, which skips what can't hold a colour faithfully.
    #[test]
    fn an_input_converts_to_its_first_valid_combination() {
        let accepts = color_accepts(
            vec![ColorSpace::LinearSrgb, ColorSpace::Srgb],
            vec![AlphaEncoding::Premultiplied],
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        );
        let linear_f16 = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            float(FloatWidth::F16, ColorRange::Overshoot),
        );
        let srgb_u8_straight = color(ColorSpace::Srgb, AlphaEncoding::Straight, ColorWidth::U8);
        assert_eq!(
            accepts.conversion(&TypeKind::Color, Some(&linear_f16)),
            EncodingConversion::Accepted
        );
        // Linear in 8 bits is skipped: it would band.
        assert_eq!(
            accepts.conversion(&TypeKind::Color, Some(&srgb_u8_straight)),
            EncodingConversion::To(linear_f16)
        );
    }

    /// A display colour in range in a float width is its overshooting twin,
    /// and in linear light it is light, bit for bit: it needs no conversion
    /// where either is accepted.
    #[test]
    fn a_colour_in_range_is_accepted_as_its_wider_twins() {
        let linear_f16 = |range| {
            color_accepts(
                vec![ColorSpace::LinearSrgb],
                vec![AlphaEncoding::Premultiplied],
                vec![NormalizedWidth::F16],
                range,
            )
        };
        let arriving = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            float(FloatWidth::F16, ColorRange::InRange),
        );
        for kind in [TypeKind::Color, TypeKind::Radiance] {
            assert_eq!(
                linear_f16(AcceptedRange::Overshoot).conversion(&kind, Some(&arriving)),
                EncodingConversion::Accepted
            );
        }
        let unorm = color(
            ColorSpace::Srgb,
            AlphaEncoding::Premultiplied,
            ColorWidth::U8,
        );
        assert_ne!(
            linear_f16(AcceptedRange::Overshoot).conversion(&TypeKind::Radiance, Some(&unorm)),
            EncodingConversion::Accepted
        );
        let overshooting = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            float(FloatWidth::F16, ColorRange::Overshoot),
        );
        assert_eq!(
            linear_f16(AcceptedRange::InRange(InRange::Required))
                .conversion(&TypeKind::Color, Some(&overshooting)),
            EncodingConversion::To(arriving),
            "clamped into range"
        );
    }

    /// An input reading [0, 1] only says why; one listing 8-bit encodings
    /// only is in range by its storage; one keeping an overshoot is not.
    #[test]
    fn an_input_in_range_says_why() {
        let srgb = |widths, range| {
            color_accepts(
                vec![ColorSpace::Srgb],
                vec![AlphaEncoding::Straight],
                widths,
                range,
            )
        };
        let required = srgb(
            vec![NormalizedWidth::F16],
            AcceptedRange::InRange(InRange::Required),
        );
        assert_eq!(required.in_range(&TypeKind::Color), Some(InRange::Required));
        let eight_bits = srgb(vec![NormalizedWidth::U8], AcceptedRange::Overshoot);
        assert_eq!(
            eight_bits.in_range(&TypeKind::Color),
            Some(InRange::Storage)
        );
        let floats = srgb(
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        );
        assert_eq!(floats.in_range(&TypeKind::Color), None);
        assert_eq!(
            Accepts::only(Encoding::SRGB_U8_STRAIGHT).in_range(&TypeKind::Color),
            Some(InRange::Storage)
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
            range: AcceptedRange::Overshoot,
            alpha_removal: AlphaRemoval::default(),
        });
        let incoming = color(
            ColorSpace::Srgb,
            AlphaEncoding::Straight,
            float(FloatWidth::F32, ColorRange::Overshoot),
        );
        assert_eq!(
            from_slot.conversion(&TypeKind::Color, Some(&incoming)),
            EncodingConversion::AtRuntime
        );
    }
}
