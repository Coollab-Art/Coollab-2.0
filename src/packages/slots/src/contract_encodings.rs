use crate::{
    AlphaEncoding, AlphaRemoval, ColorRange, ColorSpaceId, Encoding, Format, Held, RadianceToColor,
    SlotId, StorageFormats, Stored, ValueType,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result};

/// The encodings an input reads, best first: the compiler converts what arrives in another
/// encoding to the first one. A new encoding is accepted only where a slot lists it, or by a
/// reader declaring it takes any (`AcceptedEncodings::Any`). How what it reads sits in memory is
/// its storage requirement's (`StorageRequirement`), beside it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AcceptedEncodings {
    /// Whatever arrives, as it is: a reader whose work holds in every
    /// encoding (a mipmap, a conversion, a join, an attachment).
    Any,
    /// One of these: a short list of whole encodings, a colour's included.
    List(Vec<Encoding>),
    /// A colour, part by part: of each ValueType it reads, every combination of its parts, the
    /// first space, then the first alpha preferred.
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
    pub spaces: Part<ColorSpaceId>,
    pub alphas: Part<AlphaEncoding>,
    /// Which `Color`s it reads.
    pub range: AcceptedRange,
}

/// The `Radiance` encodings an input reads: linear, relative to the
/// reference white.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct RadianceParts {
    pub alphas: Part<AlphaEncoding>,
}

/// What an input reading data known only at runtime takes as it arrives: data in an encoding
/// holding as one it lists (`Stored::holds_as`'s question of the compiler, asked at runtime), in a
/// format it allows, any where it requires no storage.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct AcceptedAsItIs {
    pub encodings: Vec<Encoding>,
    pub formats: Option<StorageFormats>,
}

impl AcceptedAsItIs {
    /// Whether data stored as `stored` is read as it is.
    pub fn accepts(&self, stored: &Stored) -> bool {
        let encoding = stored.encoding();
        (self.encodings.iter()).any(|accepted| encoding.holds_as(accepted))
            && (self.formats.as_ref()).is_none_or(|formats| formats.allows(&stored.format()))
    }
}

impl ColorAccepts {
    /// Reads every `Color` encoding with `alpha` - and the other alpha, after it, unless opaque -
    /// in every space, the first listed what a conversion targets; `Radiance` shown as a `Color`
    /// by default.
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
                spaces: Part::List(ColorSpaceId::iter().collect()),
                alphas: Part::List(alphas),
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
    /// in what holds as `Radiance` (linear light).
    pub fn of_value_type(&self, value_type: &ValueType) -> ColorAccepts {
        match value_type {
            ValueType::Radiance => ColorAccepts {
                color: self.color.as_ref().map(|color| ColorParts {
                    spaces: Part::List(vec![ColorSpaceId::LinearSrgb]),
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

    /// Reads a `Color` with `alpha` - premultiplied, or none - in the space the input `space`
    /// holds, known only at runtime: what code reads such a colour as
    /// (`CodeEncoding::ColorSpaceAtRuntime`), converting what arrives itself.
    pub fn in_space_of(space: SlotId, alpha: AlphaEncoding) -> ColorAccepts {
        ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::NamedBy(space),
                alphas: Part::List(vec![alpha]),
                range: AcceptedRange::Overshoot,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        }
    }

    /// The inputs its parts name, whose values are known only at runtime.
    pub fn slots_named(&self) -> impl Iterator<Item = &SlotId> {
        let color = self
            .color
            .iter()
            .flat_map(|color| [part_slot(&color.spaces), part_slot(&color.alphas)]);
        let radiance = self
            .radiance
            .iter()
            .map(|radiance| part_slot(&radiance.alphas));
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
    /// Its encodings, best first; `None` when a part is another input's.
    fn listed(&self) -> Option<Vec<Encoding>> {
        let (Part::List(spaces), Part::List(alphas)) = (&self.spaces, &self.alphas) else {
            return None;
        };
        let range = match self.range {
            AcceptedRange::Overshoot => ColorRange::Overshoot,
            AcceptedRange::InRange(_) => ColorRange::InRange,
        };
        Some(
            spaces
                .iter()
                .flat_map(|&space| {
                    alphas.iter().map(move |&alpha| Encoding::Color {
                        space: space.with_range(range),
                        alpha,
                    })
                })
                .collect(),
        )
    }
}

impl RadianceParts {
    /// Its encodings, best first; `None` when a part is another input's.
    fn listed(&self) -> Option<Vec<Encoding>> {
        let Part::List(alphas) = &self.alphas else {
            return None;
        };
        Some(
            alphas
                .iter()
                .map(|&alpha| Encoding::relative_radiance(alpha))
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

/// Which `Color`s an input reads: an overshoot kept, or [0, 1] only, saying why.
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
/// input of the same interface holds, known only at runtime (a blend's space).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Part<T> {
    List(Vec<T>),
    NamedBy(SlotId),
}

/// What an output produces: what it holds, fixed - a value's encoding, or stored data's whole
/// description -, or followed from its inputs.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ProducedEncoding {
    Fixed(Held),
    /// What the input named received, after the conversion the compiler
    /// inserted in front of it, its format included.
    SameAs(SlotId),
    /// What the input named holds as its value: a whole stored description.
    NamedBy(SlotId),
    /// Known only from the data, which carries it (a file loaded).
    AtRuntime,
    /// The join of what the `Color` inputs named received, after their
    /// conversions (`Stored::join`): an image rendered from all of them,
    /// in the widest of their formats, the space and alpha they agree on.
    /// Resolved at compile time when each is known, at runtime otherwise
    /// (`294-Declared Image Kinds and the Encoding Join.md`).
    Join(Vec<SlotId>),
}

impl ProducedEncoding {
    /// What a CPU value of `value_type` is produced in (`Encoding::of_cpu_value`), a single
    /// value: known only at runtime for a ValueType whose values have no such encoding yet.
    pub fn of_cpu_value(value_type: ValueType) -> Self {
        Encoding::of_cpu_value(value_type).map_or(ProducedEncoding::AtRuntime, |encoding| {
            ProducedEncoding::Fixed(Held::Value(encoding))
        })
    }

    /// Stored data of `stored`.
    pub fn stored(stored: Stored) -> Self {
        ProducedEncoding::Fixed(Held::Stored(stored))
    }

    /// The encoding it produces, where fixed.
    pub fn fixed_encoding(&self) -> Option<Encoding> {
        let ProducedEncoding::Fixed(held) = self else {
            return None;
        };
        Some(held.encoding())
    }
}

/// How a value arriving at an input is adapted to it, its encoding and its format told apart: a
/// conversion for an encoding the input doesn't read, a bake for data in a format it doesn't.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InputAdaptation {
    /// It arrives as the input reads it.
    None,
    /// It is converted to this, the best accepted encoding, stored as `Stored::conversion_target`
    /// says.
    Convert(Held),
    /// It is in an accepted encoding, but stored in a format the input doesn't read: it is baked
    /// into this one, the first it allows admitting its encoding.
    Bake(Format),
    /// What arrives, or what is accepted, is known only at runtime: a conversion checks it then,
    /// and passes it through on a match.
    AtRuntime,
}

impl AcceptedEncodings {
    pub fn only(encoding: Encoding) -> Self {
        AcceptedEncodings::List(vec![encoding])
    }

    /// The encoding a CPU value of `value_type` is held in (`Encoding::of_cpu_value`):
    /// what a CPU op reading a value accepts, as nothing else can arrive.
    /// Any for a ValueType whose values have no such encoding yet.
    pub fn of_cpu_value(value_type: ValueType) -> Self {
        Encoding::of_cpu_value(value_type).map_or(AcceptedEncodings::Any, AcceptedEncodings::only)
    }

    /// How a colour with alpha loses it when converted to an accepted one
    /// without: a list's always composites over black.
    pub fn alpha_removal(&self) -> AlphaRemoval {
        match self {
            AcceptedEncodings::Any | AcceptedEncodings::List(_) => AlphaRemoval::default(),
            AcceptedEncodings::Color(colors) => colors.alpha_removal,
        }
    }

    /// How `Radiance` is shown as a `Color` where it reads none: a list's is
    /// tonemapped.
    pub fn radiance_to_color(&self) -> RadianceToColor {
        match self {
            AcceptedEncodings::Any | AcceptedEncodings::List(_) => RadianceToColor::default(),
            AcceptedEncodings::Color(colors) => colors.radiance_to_color,
        }
    }

    /// Whether it reads a `Color` in the space another input names, known only at runtime:
    /// what code converting what arrives itself accepts (`ColorAccepts::in_space_of`).
    pub fn reads_color_in_a_space_at_runtime(&self) -> bool {
        matches!(
            self,
            AcceptedEncodings::Color(ColorAccepts {
                color: Some(ColorParts {
                    spaces: Part::NamedBy(_),
                    ..
                }),
                ..
            })
        )
    }

    /// The encodings it accepts for `value_type`, best first, none for a ValueType it
    /// reads none of; `None` when a part is another input's, known only at
    /// runtime, or when it takes any.
    pub fn listed(&self, value_type: &ValueType) -> Option<Cow<'_, [Encoding]>> {
        let colors = match self {
            AcceptedEncodings::Any => return None,
            AcceptedEncodings::List(list) => return Some(Cow::Borrowed(list)),
            AcceptedEncodings::Color(colors) => colors,
        };
        match (value_type, &colors.color, &colors.radiance) {
            (ValueType::Color, Some(color), _) => color.listed().map(Cow::Owned),
            (ValueType::Radiance, _, Some(radiance)) => radiance.listed().map(Cow::Owned),
            _ => Some(Cow::Borrowed(&[])),
        }
    }

    /// `Some` when every encoding it accepts for `value_type` holds [0, 1] only:
    /// the reason it declares, else `ClampReason::Storage`.
    /// `None` when it keeps an overshoot, or decides at runtime.
    pub fn clamp_reason(&self, value_type: &ValueType) -> Option<ClampReason> {
        let listed = self.listed(value_type)?;
        if listed.is_empty() || !listed.iter().all(Encoding::is_in_range) {
            return None;
        }
        Some(match self {
            AcceptedEncodings::Color(ColorAccepts {
                color:
                    Some(ColorParts {
                        range: AcceptedRange::InRange(why),
                        ..
                    }),
                ..
            }) => *why,
            AcceptedEncodings::Any | AcceptedEncodings::Color(_) | AcceptedEncodings::List(_) => {
                ClampReason::Storage
            }
        })
    }

    /// What a value of `value_type` arriving `incoming` - `None` when known only at runtime -
    /// needs at an input accepting these encodings and storing them in `formats`. A conversion's
    /// target in range where what arrives is, so data in range keeps a unorm format. An internal
    /// error for a contract its verification refuses: one accepting nothing, or requiring formats
    /// none of which admits what it accepts.
    pub fn adaptation(
        &self,
        value_type: &ValueType,
        incoming: Option<&Held>,
        formats: Option<&StorageFormats>,
    ) -> Result<InputAdaptation> {
        let formats_allow = |held: &Held| match (formats, held.format()) {
            (Some(formats), Some(format)) => formats.allows(&format),
            (Some(_) | None, None) | (None, Some(_)) => true,
        };
        let bake = |held: &Held, formats: &StorageFormats| {
            Ok(InputAdaptation::Bake(
                formats.first_admitting(&held.encoding())?,
            ))
        };
        if *self == AcceptedEncodings::Any {
            return match (incoming, formats) {
                (_, None) => Ok(InputAdaptation::None),
                (Some(incoming), Some(_)) if formats_allow(incoming) => Ok(InputAdaptation::None),
                (Some(incoming), Some(formats)) => bake(incoming, formats),
                (None, Some(_)) => Ok(InputAdaptation::AtRuntime),
            };
        }
        let (Some(listed), Some(incoming)) = (self.listed(value_type), incoming) else {
            return Ok(InputAdaptation::AtRuntime);
        };
        let encoding = incoming.encoding();
        if listed.iter().any(|accepted| encoding.holds_as(accepted)) {
            return match (formats_allow(incoming), formats) {
                (true, _) | (false, None) => Ok(InputAdaptation::None),
                (false, Some(formats)) => bake(incoming, formats),
            };
        }
        let mut target = AcceptedEncodings::best_target(&listed, Some(&encoding))
            .with_internal_context(|| format!("an input accepting no {value_type:?}"))?;
        if encoding.is_in_range() {
            target = target.narrowed_into_range();
        }
        Ok(InputAdaptation::Convert(match incoming {
            Held::Value(_) => Held::Value(target),
            Held::Stored(stored) => {
                Held::Stored(Stored::conversion_target(target, Some(stored), formats)?)
            }
        }))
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
    use crate::{ColorSpace, Stored};

    fn color_accepts(
        spaces: Vec<ColorSpaceId>,
        alphas: Vec<AlphaEncoding>,
        range: AcceptedRange,
    ) -> AcceptedEncodings {
        AcceptedEncodings::Color(ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::List(spaces),
                alphas: Part::List(alphas),
                range,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        })
    }

    fn stored(encoding: Encoding, format: Format) -> Held {
        Held::Stored(Stored::new(encoding, format).unwrap())
    }

    /// What arrives accepted passes; anything else is converted to the first combination, kept in
    /// its format where it holds the target, else in floats.
    #[test]
    fn an_input_converts_to_its_first_combination() {
        let accepts = color_accepts(
            vec![ColorSpaceId::LinearSrgb, ColorSpaceId::Srgb],
            vec![AlphaEncoding::Premultiplied],
            AcceptedRange::Overshoot,
        );
        let linear_f16 = stored(
            Encoding::color(
                ColorSpace::LinearSrgb {
                    range: ColorRange::Overshoot,
                },
                AlphaEncoding::Premultiplied,
            ),
            Format::F16,
        );
        assert_eq!(
            accepts
                .adaptation(&ValueType::Color, Some(&linear_f16), None)
                .unwrap(),
            InputAdaptation::None
        );
        // Linear in 8 bits would band: the conversion goes to floats.
        let linear_in_range_f16 = stored(
            Encoding::color(
                ColorSpace::LinearSrgb {
                    range: ColorRange::InRange,
                },
                AlphaEncoding::Premultiplied,
            ),
            Format::F16,
        );
        assert_eq!(
            accepts
                .adaptation(
                    &ValueType::Color,
                    Some(&Held::Stored(Stored::SRGB_U8_STRAIGHT)),
                    None
                )
                .unwrap(),
            InputAdaptation::Convert(linear_in_range_f16)
        );
    }

    /// The target encodings of today's contracts: every colour read as it arrives, in any
    /// space and alpha; an image read by a GL-hosted shader in sRGB straight, an overshoot kept.
    #[test]
    fn the_targets_of_the_usual_contracts() {
        let working =
            AcceptedEncodings::Color(ColorAccepts::every_color(AlphaEncoding::Premultiplied));
        let conversion = |accepts: &AcceptedEncodings, incoming: Held| {
            accepts
                .adaptation(&ValueType::Color, Some(&incoming), None)
                .unwrap()
        };
        let target =
            |accepts: &AcceptedEncodings, incoming: Held| match conversion(accepts, incoming) {
                InputAdaptation::Convert(target) => target.encoding(),
                other => panic!("{other:?}"),
            };
        let srgb_overshoot = stored(
            Encoding::color(
                ColorSpace::Srgb {
                    range: ColorRange::Overshoot,
                },
                AlphaEncoding::Straight,
            ),
            Format::F16,
        );
        assert_eq!(conversion(&working, srgb_overshoot), InputAdaptation::None);
        assert_eq!(
            conversion(&working, Held::Stored(Stored::SRGB_U8_STRAIGHT)),
            InputAdaptation::None
        );
        let gl_texture = color_accepts(
            vec![ColorSpaceId::Srgb],
            vec![AlphaEncoding::Straight],
            AcceptedRange::Overshoot,
        );
        let linear_overshoot = stored(
            Encoding::linear_color(AlphaEncoding::Premultiplied),
            Format::F16,
        );
        assert_eq!(
            target(&gl_texture, linear_overshoot),
            Encoding::color(
                ColorSpace::Srgb {
                    range: ColorRange::Overshoot
                },
                AlphaEncoding::Straight
            )
        );
    }

    /// An input reading linear colours stored in 16-bit floats tells a conversion - another
    /// encoding arrives - from a bake - an accepted encoding in another format.
    #[test]
    fn a_conversion_and_a_bake_are_told_apart() {
        let linear = Encoding::linear_color(AlphaEncoding::Premultiplied);
        let accepts = AcceptedEncodings::only(linear);
        let required = StorageFormats::One(Format::F16);
        assert_eq!(
            accepts
                .adaptation(
                    &ValueType::Color,
                    Some(&stored(linear, Format::F32)),
                    Some(&required)
                )
                .unwrap(),
            InputAdaptation::Bake(Format::F16)
        );
        assert_eq!(
            accepts
                .adaptation(
                    &ValueType::Color,
                    Some(&stored(linear, Format::F16)),
                    Some(&required)
                )
                .unwrap(),
            InputAdaptation::None
        );
        let srgb = Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::Overshoot,
            },
            AlphaEncoding::Straight,
        );
        assert_eq!(
            accepts
                .adaptation(
                    &ValueType::Color,
                    Some(&stored(srgb, Format::F16)),
                    Some(&required)
                )
                .unwrap(),
            InputAdaptation::Convert(stored(linear, Format::F16))
        );
        assert_eq!(
            accepts
                .adaptation(&ValueType::Color, Some(&Held::Value(linear)), None)
                .unwrap(),
            InputAdaptation::None,
            "a single value has no format to bake"
        );
    }

    /// A `Color` in range is its overshooting twin, and in linear light it is `Radiance`: it
    /// needs no conversion where either is accepted.
    #[test]
    fn a_colour_in_range_is_accepted_as_its_wider_twins() {
        let linear = |range| {
            let AcceptedEncodings::Color(colors) = color_accepts(
                vec![ColorSpaceId::LinearSrgb],
                vec![AlphaEncoding::Premultiplied],
                range,
            ) else {
                unreachable!()
            };
            AcceptedEncodings::Color(ColorAccepts {
                radiance: Some(RadianceParts {
                    alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
                }),
                ..colors
            })
        };
        let in_range = Encoding::color(
            ColorSpace::LinearSrgb {
                range: ColorRange::InRange,
            },
            AlphaEncoding::Premultiplied,
        );
        let arriving = stored(in_range, Format::F16);
        for value_type in [ValueType::Color, ValueType::Radiance] {
            assert_eq!(
                linear(AcceptedRange::Overshoot)
                    .adaptation(&value_type, Some(&arriving), None)
                    .unwrap(),
                InputAdaptation::None
            );
        }
        let srgb = stored(
            Encoding::color(
                ColorSpace::Srgb {
                    range: ColorRange::InRange,
                },
                AlphaEncoding::Premultiplied,
            ),
            Format::UNORM8,
        );
        assert_ne!(
            linear(AcceptedRange::Overshoot)
                .adaptation(&ValueType::Radiance, Some(&srgb), None)
                .unwrap(),
            InputAdaptation::None
        );
        let overshooting = stored(
            Encoding::linear_color(AlphaEncoding::Premultiplied),
            Format::F16,
        );
        assert_eq!(
            linear(AcceptedRange::InRange(ClampReason::Display))
                .adaptation(&ValueType::Color, Some(&overshooting), None)
                .unwrap(),
            InputAdaptation::Convert(arriving),
            "clamped into range"
        );
    }

    /// A reader of no `Radiance` lists none, and shows it as a `Color`; a
    /// reader of `Radiance` alone reads a `Color` as `Radiance`.
    #[test]
    fn a_kind_read_by_no_part_is_read_as_the_other() {
        let AcceptedEncodings::Color(srgb) = color_accepts(
            vec![ColorSpaceId::Srgb],
            vec![AlphaEncoding::Straight],
            AcceptedRange::Overshoot,
        ) else {
            unreachable!()
        };
        assert_eq!(
            AcceptedEncodings::Color(srgb.clone())
                .listed(&ValueType::Radiance)
                .as_deref(),
            Some(&[][..])
        );
        assert_eq!(srgb.reads_as(ValueType::Radiance), ValueType::Color);
        assert_eq!(srgb.reads_as(ValueType::Color), ValueType::Color);
        let radiance_alone = ColorAccepts {
            color: None,
            radiance: Some(RadianceParts {
                alphas: Part::List(vec![AlphaEncoding::Straight]),
            }),
            ..srgb
        };
        assert_eq!(
            radiance_alone.reads_as(ValueType::Color),
            ValueType::Radiance
        );
    }

    /// An input reading [0, 1] only says why; one listing encodings in range only is in range by
    /// its storage; one keeping an overshoot is not.
    #[test]
    fn an_input_in_range_says_why() {
        let srgb = |range| {
            color_accepts(
                vec![ColorSpaceId::Srgb],
                vec![AlphaEncoding::Straight],
                range,
            )
        };
        assert_eq!(
            srgb(AcceptedRange::InRange(ClampReason::Display)).clamp_reason(&ValueType::Color),
            Some(ClampReason::Display)
        );
        assert_eq!(
            srgb(AcceptedRange::Overshoot).clamp_reason(&ValueType::Color),
            None
        );
        assert_eq!(
            AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE)
                .clamp_reason(&ValueType::Color),
            Some(ClampReason::Storage)
        );
    }

    /// A reader taking any encoding converts nothing, known or not.
    #[test]
    fn a_reader_of_any_encoding_converts_nothing() {
        let srgb_u8 = Held::Stored(Stored::SRGB_U8_STRAIGHT);
        for incoming in [Some(&srgb_u8), None] {
            assert_eq!(
                AcceptedEncodings::Any
                    .adaptation(&ValueType::Color, incoming, None)
                    .unwrap(),
                InputAdaptation::None
            );
        }
    }

    /// What is known only at runtime, arriving or accepted, is checked then.
    #[test]
    fn a_runtime_encoding_is_checked_at_runtime() {
        let accepts = AcceptedEncodings::only(Encoding::Number);
        assert_eq!(
            accepts.adaptation(&ValueType::Number, None, None).unwrap(),
            InputAdaptation::AtRuntime
        );
        let from_slot = AcceptedEncodings::Color(ColorAccepts {
            color: Some(ColorParts {
                spaces: Part::NamedBy(SlotId::new("space").unwrap()),
                alphas: Part::List(vec![AlphaEncoding::Straight]),
                range: AcceptedRange::Overshoot,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        });
        let incoming = stored(
            Encoding::color(
                ColorSpace::Srgb {
                    range: ColorRange::Overshoot,
                },
                AlphaEncoding::Straight,
            ),
            Format::F32,
        );
        assert_eq!(
            from_slot
                .adaptation(&ValueType::Color, Some(&incoming), None)
                .unwrap(),
            InputAdaptation::AtRuntime
        );
    }
}
