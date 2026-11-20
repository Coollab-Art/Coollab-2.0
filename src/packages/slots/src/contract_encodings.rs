use crate::{
    AlphaEncoding, AlphaRemoval, ColorRange, ColorSpace, ColorStorage, Encoding, NormalizedWidth,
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

impl ColorAccepts {
    /// The same, for colours of `kind`: light is linear, so it is accepted
    /// in linear light only, at the float widths listed. What a generic
    /// colour input accepts once bound (`InputSlotContract::bound_leaf_accepts`).
    pub fn of_kind(&self, kind: &TypeKind) -> ColorAccepts {
        match kind {
            TypeKind::Radiance => ColorAccepts {
                spaces: Part::List(vec![ColorSpace::LinearSrgb]),
                widths: match &self.widths {
                    Part::List(widths) => Part::List(
                        widths
                            .iter()
                            .copied()
                            .filter(|&width| {
                                matches!(
                                    ColorStorage::new(width, ColorRange::Overshoot),
                                    ColorStorage::Float { .. }
                                )
                            })
                            .collect(),
                    ),
                    Part::NamedBy(slot) => Part::NamedBy(slot.clone()),
                },
                ..self.clone()
            },
            _ => self.clone(),
        }
    }
}

/// Which display colours an input reads: an overshoot kept in a float
/// width, or [0, 1] only, saying why.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AcceptedRange {
    Overshoot,
    InRange(ClampReason),
}

/// Why an input reads display colours in [0, 1] only, which decides whether
/// the compiler's clamp of an overshoot is worth a warning
/// (`271-Color and Radiance.md`).
// TODO(Color) no contract declares `Required` or `Display` yet: the window
// is clamped by the root's conversion, which reads no `Accepts`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ClampReason {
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
    pub storage: Produced<ColorStorage>,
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
                    let width = ColorStorage::new(width, range);
                    if let Ok(encoding) = Encoding::color(kind, space, alpha, width) {
                        listed.push(encoding);
                    }
                }
            }
        }
        Some(listed)
    }

    /// `Some` when every encoding it accepts for `kind` holds [0, 1] only:
    /// the reason it declares, else `ClampReason::Storage` (an 8-bit width).
    /// `None` when it keeps an overshoot, or decides at runtime.
    pub fn clamp_reason(&self, kind: &TypeKind) -> Option<ClampReason> {
        let listed = self.listed(kind)?;
        if listed.is_empty() || !listed.iter().all(Encoding::is_in_range) {
            return None;
        }
        Some(match self {
            Accepts::Color(ColorAccepts {
                range: AcceptedRange::InRange(why),
                ..
            }) => *why,
            Accepts::Color(_) | Accepts::List(_) => ClampReason::Storage,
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
        match Accepts::best_target(&listed, Some(incoming)) {
            Some(best) => EncodingConversion::To(best),
            // A contract accepting nothing fails its verification, so this is
            // never reached by a verified one.
            None => EncodingConversion::AtRuntime,
        }
    }

    /// The encoding of `listed` (best first) what arrives in `incoming` -
    /// `None` when known only at runtime, which may overshoot - is converted
    /// to: the first keeping an overshoot when what arrives may hold one,
    /// else the first. `None` when `listed` is empty.
    pub fn best_target(listed: &[Encoding], incoming: Option<&Encoding>) -> Option<Encoding> {
        let may_overshoot = incoming.is_none_or(|incoming| !incoming.is_in_range());
        let keeping_an_overshoot = listed
            .iter()
            .find(|encoding| encoding.kind().is_color() && !encoding.is_in_range());
        match keeping_an_overshoot {
            Some(best) if may_overshoot => Some(*best),
            Some(_) | None => listed.first().copied(),
        }
    }

    /// [`Self::best_target`] among those of `listed` of `incoming`'s own
    /// kind, once what arrives is known: a display colour is not made light,
    /// nor light a display colour, where the reader accepts its own kind.
    /// `None` when it accepts none of it.
    pub fn best_target_of_its_kind(listed: &[Encoding], incoming: &Encoding) -> Option<Encoding> {
        let of_its_kind: Vec<Encoding> = listed
            .iter()
            .filter(|encoding| encoding.kind() == incoming.kind())
            .copied()
            .collect();
        Self::best_target(&of_its_kind, Some(incoming))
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

    fn color(space: ColorSpace, alpha: AlphaEncoding, storage: ColorStorage) -> Encoding {
        Encoding::Color {
            storage,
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
            AcceptedRange::Overshoot,
        );
        let linear_f16 = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        );
        let srgb_u8_straight = color(ColorSpace::Srgb, AlphaEncoding::Straight, ColorStorage::U8);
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

    /// An overshoot arriving in an encoding not accepted is converted to the
    /// first accepted that keeps it, though a narrower one is listed first.
    #[test]
    fn an_overshoot_is_converted_to_an_encoding_keeping_it() {
        let isf_image = color_accepts(
            vec![ColorSpace::Srgb],
            vec![AlphaEncoding::Straight],
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        );
        let srgb = |storage| color(ColorSpace::Srgb, AlphaEncoding::Straight, storage);
        let linear_overshoot = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        );
        assert_eq!(
            isf_image.conversion(&TypeKind::Color, Some(&linear_overshoot)),
            EncodingConversion::To(srgb(ColorStorage::float(
                FloatWidth::F16,
                ColorRange::Overshoot
            )))
        );
        let linear_in_range = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
        );
        assert_eq!(
            isf_image.conversion(&TypeKind::Color, Some(&linear_in_range)),
            EncodingConversion::To(srgb(ColorStorage::U8))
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
            ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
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
            ColorStorage::U8,
        );
        assert_ne!(
            linear_f16(AcceptedRange::Overshoot).conversion(&TypeKind::Radiance, Some(&unorm)),
            EncodingConversion::Accepted
        );
        let overshooting = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        );
        assert_eq!(
            linear_f16(AcceptedRange::InRange(ClampReason::Required))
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
            AcceptedRange::InRange(ClampReason::Required),
        );
        assert_eq!(
            required.clamp_reason(&TypeKind::Color),
            Some(ClampReason::Required)
        );
        let eight_bits = srgb(vec![NormalizedWidth::U8], AcceptedRange::Overshoot);
        assert_eq!(
            eight_bits.clamp_reason(&TypeKind::Color),
            Some(ClampReason::Storage)
        );
        let floats = srgb(
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        );
        assert_eq!(floats.clamp_reason(&TypeKind::Color), None);
        assert_eq!(
            Accepts::only(Encoding::SRGB_U8_STRAIGHT).clamp_reason(&TypeKind::Color),
            Some(ClampReason::Storage)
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
            ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
        );
        assert_eq!(
            from_slot.conversion(&TypeKind::Color, Some(&incoming)),
            EncodingConversion::AtRuntime
        );
    }
}
