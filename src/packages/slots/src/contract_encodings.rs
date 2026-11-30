use crate::{
    AlphaEncoding, AlphaRemoval, ColorRange, ColorSpace, ColorStorage, Encoding, FloatWidth,
    NormalizedWidth, RadianceToColor, RadianceUnit, SlotId, ValueType,
};
use serde::{Deserialize, Serialize};

/// What an input accepts, best first: the compiler converts what arrives in
/// another encoding to the first one. A new encoding is accepted only where
/// a slot lists it, or by a reader declaring it takes any (`Accepts::any`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Accepts {
    /// Whatever arrives, as it is: a reader whose work holds in every
    /// encoding (a mipmap, a conversion, a join, an attachment).
    Any,
    /// One of these: a short list of whole encodings, a colour's included.
    List(Vec<Encoding>),
    /// A colour, part by part: of each ValueType it reads, every combination of
    /// its parts making a valid encoding (`Encoding::color`), the first
    /// space, then the first alpha, then the first width preferred.
    Color(ColorAccepts),
}

/// The colours an input reads, of each ValueType.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ColorAccepts {
    /// The `Color`s it reads; `None` for a reader of `Radiance` alone, a
    /// `Color` arriving read as `Radiance` (`Color < Radiance`).
    pub color: Option<ColorParts>,
    /// The `Radiance` it reads; `None` for a reader of `Color` alone,
    /// `Radiance` arriving shown as a `Color` (`radiance_to_color`).
    pub radiance: Option<RadianceParts>,
    /// How a colour with alpha loses it when converted to an accepted one
    /// without (`AlphaEncoding::Opaque`). Only `Drop` where an alpha part
    /// may be `Opaque` (`Signature::verify`).
    pub alpha_removal: AlphaRemoval,
    /// How `Radiance` is shown as a `Color`, for a reader of no `Radiance`.
    pub radiance_to_color: RadianceToColor,
}

/// The `Color` encodings an input reads.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ColorParts {
    pub spaces: Part<ColorSpace>,
    pub alphas: Part<AlphaEncoding>,
    pub widths: Part<NormalizedWidth>,
    /// Which `Color`s its float widths hold.
    pub range: AcceptedRange,
}

/// The `Radiance` encodings an input reads: linear, relative to the
/// reference white.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct RadianceParts {
    pub alphas: Part<AlphaEncoding>,
    pub widths: Part<FloatWidth>,
}

impl ColorAccepts {
    /// Reads every `Color` encoding of a type whose working alpha is `alpha`
    /// (`LeafType::working_alpha`: any alpha unless opaque), the working
    /// one first (`Encoding::working_color`), which a conversion targets;
    /// `Radiance` shown as a `Color` by default.
    pub fn every_color(alpha: AlphaEncoding) -> ColorAccepts {
        let alphas = match alpha {
            AlphaEncoding::Opaque => vec![AlphaEncoding::Opaque],
            AlphaEncoding::Premultiplied => {
                vec![AlphaEncoding::Premultiplied, AlphaEncoding::Straight]
            }
            AlphaEncoding::Straight => vec![AlphaEncoding::Straight, AlphaEncoding::Premultiplied],
        };
        ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::List(vec![Encoding::WORKING_COLOR_SPACE, ColorSpace::Srgb]),
                alphas: Part::List(alphas),
                widths: Part::List(vec![
                    Encoding::WORKING_COLOR_STORAGE.width(),
                    NormalizedWidth::F32,
                    NormalizedWidth::U16,
                    NormalizedWidth::U8,
                ]),
                range: AcceptedRange::Overshoot,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        }
    }

    /// The same, for colours of `value_type`: what a generic colour input accepts
    /// once bound (`InputSlotContract::bound_leaf_accepts`). Bound to a
    /// `Color`, it reads no `Radiance`; bound to `Radiance`, a `Color` only
    /// in what holds as `Radiance` (linear light, a float width).
    pub fn of_value_type(&self, value_type: &ValueType) -> ColorAccepts {
        match value_type {
            ValueType::Radiance => ColorAccepts {
                color: self.color.as_ref().map(|color| ColorParts {
                    spaces: Part::List(vec![ColorSpace::LinearSrgb]),
                    widths: match &color.widths {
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
                    ..color.clone()
                }),
                ..self.clone()
            },
            _ => ColorAccepts {
                radiance: None,
                ..self.clone()
            },
        }
    }

    /// The ValueType it reads a colour of `value_type` as: its own, unless it reads
    /// none of it - then `Radiance` is shown as a `Color`, and a `Color`
    /// read as `Radiance`.
    pub fn reads_as(&self, value_type: ValueType) -> ValueType {
        match value_type {
            ValueType::Radiance if self.radiance.is_none() => ValueType::Color,
            ValueType::Color if self.color.is_none() => ValueType::Radiance,
            value_type => value_type,
        }
    }

    /// The inputs its parts name, whose values are known only at runtime.
    pub fn slots_named(&self) -> impl Iterator<Item = &SlotId> {
        let color = self.color.iter().flat_map(|color| {
            [
                part_slot(&color.spaces),
                part_slot(&color.alphas),
                part_slot(&color.widths),
            ]
        });
        let radiance = self
            .radiance
            .iter()
            .flat_map(|radiance| [part_slot(&radiance.alphas), part_slot(&radiance.widths)]);
        color.chain(radiance).flatten()
    }

    /// The alphas it lists, of either ValueType.
    pub fn listed_alphas(&self) -> Vec<AlphaEncoding> {
        let listed = |part: &Part<AlphaEncoding>| match part {
            Part::List(alphas) => alphas.clone(),
            Part::NamedBy(_) => Vec::new(),
        };
        let color = self.color.iter().flat_map(|color| listed(&color.alphas));
        let radiance = self
            .radiance
            .iter()
            .flat_map(|radiance| listed(&radiance.alphas));
        color.chain(radiance).collect()
    }
}

impl ColorParts {
    /// Its encodings, best first, skipping what can't hold a `Color`
    /// faithfully; `None` when a part is another input's.
    fn listed(&self) -> Option<Vec<Encoding>> {
        let (Part::List(spaces), Part::List(alphas), Part::List(widths)) =
            (&self.spaces, &self.alphas, &self.widths)
        else {
            return None;
        };
        let range = match self.range {
            AcceptedRange::Overshoot => ColorRange::Overshoot,
            AcceptedRange::InRange(_) => ColorRange::InRange,
        };
        let mut listed = Vec::new();
        for &space in spaces {
            for &alpha in alphas {
                for &width in widths {
                    let storage = ColorStorage::new(width, range);
                    if let Ok(encoding) = Encoding::color(space, alpha, storage) {
                        listed.push(encoding);
                    }
                }
            }
        }
        Some(listed)
    }
}

impl RadianceParts {
    /// Its encodings, best first; `None` when a part is another input's.
    fn listed(&self) -> Option<Vec<Encoding>> {
        let (Part::List(alphas), Part::List(widths)) = (&self.alphas, &self.widths) else {
            return None;
        };
        Some(
            alphas
                .iter()
                .flat_map(|&alpha| {
                    widths
                        .iter()
                        .map(move |&width| Encoding::radiance(width, RadianceUnit::Relative, alpha))
                })
                .collect(),
        )
    }
}

/// The input `part` names, if it names one.
fn part_slot<T>(part: &Part<T>) -> Option<&SlotId> {
    match part {
        Part::List(_) => None,
        Part::NamedBy(slot) => Some(slot),
    }
}

/// Which `Color`s an input reads: an overshoot kept in a float width, or
/// [0, 1] only, saying why.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AcceptedRange {
    Overshoot,
    InRange(ClampReason),
}

/// Why an input reads `Color`s in [0, 1] only, which decides whether the
/// compiler's clamp of an overshoot is worth a warning
/// (`271-Color and Radiance.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ClampReason {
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
    /// The join of what the `Color` inputs named received, after their
    /// conversions (`Encoding::join`): an image rendered from all of them,
    /// in the widest of their storages, the space and alpha they agree on.
    /// Resolved at compile time when each is known, at runtime otherwise
    /// (`294-Declared Image Kinds and the Encoding Join.md`).
    Join(Vec<SlotId>),
}

impl Produces {
    /// What a CPU value of `value_type` is produced in (`Encoding::of_cpu_value`):
    /// known only at runtime for a ValueType whose values have no such encoding
    /// yet.
    pub fn of_cpu_value(value_type: ValueType) -> Self {
        Encoding::of_cpu_value(value_type).map_or(Produces::AtRuntime, Produces::Fixed)
    }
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

    /// The encoding a CPU value of `value_type` is held in (`Encoding::of_cpu_value`):
    /// what a CPU op reading a value accepts, as nothing else can arrive.
    /// Any for a ValueType whose values have no such encoding yet.
    pub fn of_cpu_value(value_type: ValueType) -> Self {
        Encoding::of_cpu_value(value_type).map_or(Accepts::Any, Accepts::only)
    }

    /// How a colour with alpha loses it when converted to an accepted one
    /// without: a list's always composites over black.
    pub fn alpha_removal(&self) -> AlphaRemoval {
        match self {
            Accepts::Any | Accepts::List(_) => AlphaRemoval::default(),
            Accepts::Color(colors) => colors.alpha_removal,
        }
    }

    /// How `Radiance` is shown as a `Color` where it reads none: a list's is
    /// tonemapped.
    pub fn radiance_to_color(&self) -> RadianceToColor {
        match self {
            Accepts::Any | Accepts::List(_) => RadianceToColor::default(),
            Accepts::Color(colors) => colors.radiance_to_color,
        }
    }

    /// The encodings it accepts for `value_type`, best first, none for a ValueType it
    /// reads none of; `None` when a part is another input's, known only at
    /// runtime, or when it takes any.
    pub fn listed(&self, value_type: &ValueType) -> Option<Vec<Encoding>> {
        let colors = match self {
            Accepts::Any => return None,
            Accepts::List(list) => return Some(list.clone()),
            Accepts::Color(colors) => colors,
        };
        match (value_type, &colors.color, &colors.radiance) {
            (ValueType::Color, Some(color), _) => color.listed(),
            (ValueType::Radiance, _, Some(radiance)) => radiance.listed(),
            _ => Some(Vec::new()),
        }
    }

    /// `Some` when every encoding it accepts for `value_type` holds [0, 1] only:
    /// the reason it declares, else `ClampReason::Storage` (an 8-bit width).
    /// `None` when it keeps an overshoot, or decides at runtime.
    pub fn clamp_reason(&self, value_type: &ValueType) -> Option<ClampReason> {
        let listed = self.listed(value_type)?;
        if listed.is_empty() || !listed.iter().all(Encoding::is_in_range) {
            return None;
        }
        Some(match self {
            Accepts::Color(ColorAccepts {
                color:
                    Some(ColorParts {
                        range: AcceptedRange::InRange(why),
                        ..
                    }),
                ..
            }) => *why,
            Accepts::Any | Accepts::Color(_) | Accepts::List(_) => ClampReason::Storage,
        })
    }

    /// What a value of `value_type` arriving `incoming` - `None` when known only at
    /// runtime - needs.
    pub fn conversion(
        &self,
        value_type: &ValueType,
        incoming: Option<&Encoding>,
    ) -> EncodingConversion {
        if *self == Accepts::Any {
            return EncodingConversion::Accepted;
        }
        let (Some(listed), Some(incoming)) = (self.listed(value_type), incoming) else {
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
            .find(|encoding| encoding.value_type().is_color() && !encoding.is_in_range());
        match keeping_an_overshoot {
            Some(best) if may_overshoot => Some(*best),
            Some(_) | None => listed.first().copied(),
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
            color: Some(ColorParts {
                spaces: Part::List(spaces),
                alphas: Part::List(alphas),
                widths: Part::List(widths),
                range,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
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
            accepts.conversion(&ValueType::Color, Some(&linear_f16)),
            EncodingConversion::Accepted
        );
        // Linear in 8 bits is skipped: it would band.
        assert_eq!(
            accepts.conversion(&ValueType::Color, Some(&srgb_u8_straight)),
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
            isf_image.conversion(&ValueType::Color, Some(&linear_overshoot)),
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
            isf_image.conversion(&ValueType::Color, Some(&linear_in_range)),
            EncodingConversion::To(srgb(ColorStorage::U8))
        );
    }

    /// A `Color` in range in a float width is its overshooting twin, and in
    /// linear light it is `Radiance`, bit for bit: it needs no conversion
    /// where either is accepted.
    #[test]
    fn a_colour_in_range_is_accepted_as_its_wider_twins() {
        let linear_f16 = |range| {
            let Accepts::Color(colors) = color_accepts(
                vec![ColorSpace::LinearSrgb],
                vec![AlphaEncoding::Premultiplied],
                vec![NormalizedWidth::F16],
                range,
            ) else {
                unreachable!()
            };
            Accepts::Color(ColorAccepts {
                radiance: Some(RadianceParts {
                    alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
                    widths: Part::List(vec![FloatWidth::F16]),
                }),
                ..colors
            })
        };
        let arriving = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
        );
        for value_type in [ValueType::Color, ValueType::Radiance] {
            assert_eq!(
                linear_f16(AcceptedRange::Overshoot).conversion(&value_type, Some(&arriving)),
                EncodingConversion::Accepted
            );
        }
        let unorm = color(
            ColorSpace::Srgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::U8,
        );
        assert_ne!(
            linear_f16(AcceptedRange::Overshoot).conversion(&ValueType::Radiance, Some(&unorm)),
            EncodingConversion::Accepted
        );
        let overshooting = color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        );
        assert_eq!(
            linear_f16(AcceptedRange::InRange(ClampReason::Display))
                .conversion(&ValueType::Color, Some(&overshooting)),
            EncodingConversion::To(arriving),
            "clamped into range"
        );
    }

    /// A reader of no `Radiance` lists none, and shows it as a `Color`; a
    /// reader of `Radiance` alone reads a `Color` as `Radiance`.
    #[test]
    fn a_kind_read_by_no_part_is_read_as_the_other() {
        let Accepts::Color(srgb) = color_accepts(
            vec![ColorSpace::Srgb],
            vec![AlphaEncoding::Straight],
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        ) else {
            unreachable!()
        };
        assert_eq!(
            Accepts::Color(srgb.clone()).listed(&ValueType::Radiance),
            Some(Vec::new())
        );
        assert_eq!(srgb.reads_as(ValueType::Radiance), ValueType::Color);
        assert_eq!(srgb.reads_as(ValueType::Color), ValueType::Color);
        let radiance_alone = ColorAccepts {
            color: None,
            radiance: Some(RadianceParts {
                alphas: Part::List(vec![AlphaEncoding::Straight]),
                widths: Part::List(vec![FloatWidth::F16]),
            }),
            ..srgb
        };
        assert_eq!(
            radiance_alone.reads_as(ValueType::Color),
            ValueType::Radiance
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
        let sink = srgb(
            vec![NormalizedWidth::F16],
            AcceptedRange::InRange(ClampReason::Display),
        );
        assert_eq!(
            sink.clamp_reason(&ValueType::Color),
            Some(ClampReason::Display)
        );
        let eight_bits = srgb(vec![NormalizedWidth::U8], AcceptedRange::Overshoot);
        assert_eq!(
            eight_bits.clamp_reason(&ValueType::Color),
            Some(ClampReason::Storage)
        );
        let floats = srgb(
            vec![NormalizedWidth::U8, NormalizedWidth::F16],
            AcceptedRange::Overshoot,
        );
        assert_eq!(floats.clamp_reason(&ValueType::Color), None);
        assert_eq!(
            Accepts::only(Encoding::SRGB_U8_STRAIGHT).clamp_reason(&ValueType::Color),
            Some(ClampReason::Storage)
        );
    }

    /// A reader taking any encoding converts nothing, known or not.
    #[test]
    fn a_reader_of_any_encoding_converts_nothing() {
        let srgb_u8 = color(ColorSpace::Srgb, AlphaEncoding::Straight, ColorStorage::U8);
        for incoming in [Some(&srgb_u8), None] {
            assert_eq!(
                Accepts::Any.conversion(&ValueType::Color, incoming),
                EncodingConversion::Accepted
            );
        }
    }

    /// What is known only at runtime, arriving or accepted, is checked then.
    #[test]
    fn a_runtime_encoding_is_checked_at_runtime() {
        let accepts = Accepts::only(Encoding::Number(FloatWidth::F32));
        assert_eq!(
            accepts.conversion(&ValueType::Number, None),
            EncodingConversion::AtRuntime
        );
        let from_slot = Accepts::Color(ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::NamedBy(SlotId::new("space").unwrap()),
                alphas: Part::List(vec![AlphaEncoding::Straight]),
                widths: Part::List(vec![NormalizedWidth::F32]),
                range: AcceptedRange::Overshoot,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        });
        let incoming = color(
            ColorSpace::Srgb,
            AlphaEncoding::Straight,
            ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
        );
        assert_eq!(
            from_slot.conversion(&ValueType::Color, Some(&incoming)),
            EncodingConversion::AtRuntime
        );
    }
}
