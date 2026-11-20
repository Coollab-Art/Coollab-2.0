use crate::{
    AlphaRemoval, ColorToNumber, ColorToSdrColor, Conversion, Domain, DomainFit, FrequencyUnit,
    InputSlotContract, KindConversion, NormalizedToNumber, OptionId, OutputSlotContract, Rounding,
    Shape, SimpleType, SlotType, TimeUnit, TypeKind,
};
use serde::{Deserialize, Serialize};

/// What plugging one slot into another takes in the user graph: the one
/// predicate the editor, the compiler and an importer all ask. The compiled
/// graph spells out every conversion as an explicit op either way.
#[derive(Clone, PartialEq, Debug)]
pub enum Plug {
    /// The conversion it takes, each part at its default; nothing when the
    /// types are the same.
    Allowed(Conversion),
    /// No plug: the operations that could bridge it, possibly none.
    Refused(Vec<QuickFix>),
}

/// A UiNode inserted to bridge what no conversion can: an operation with
/// inputs of its own, not a reading of the value.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum QuickFix {
    SampleImage,
    AverageColor,
    /// An Optional only plugs into something that handles its absence.
    HandleAbsence,
}

/// One end of a wire: a slot's type, the domain it declares if any, and its
/// options if an Enum.
#[derive(Clone, Copy, Debug)]
pub struct PlugEnd<'a> {
    pub slot_type: &'a SlotType,
    pub domain: Option<&'a Domain>,
    pub options: &'a [OptionId],
    /// How it loses alpha, as a reader (`Accepts::alpha_removal`): the
    /// default alpha step of a wire into it. Unread on the producing end.
    pub alpha_removal: AlphaRemoval,
}

impl<'a> PlugEnd<'a> {
    /// No domain, no option, compositing alpha over black.
    pub fn new(slot_type: &'a SlotType) -> Self {
        Self {
            slot_type,
            domain: None,
            options: &[],
            alpha_removal: AlphaRemoval::default(),
        }
    }

    /// An input of `slot_type` (its type where it is placed), with what
    /// `contract` declares of its values when known.
    pub fn of_input(slot_type: &'a SlotType, contract: Option<&'a InputSlotContract>) -> Self {
        let Some(simple) = contract.and_then(InputSlotContract::simple) else {
            return Self::new(slot_type);
        };
        Self {
            slot_type,
            domain: simple.domain.as_ref(),
            options: &simple.options,
            alpha_removal: simple.accepts.alpha_removal(),
        }
    }

    /// An output of `slot_type` (its type where it is placed), with what
    /// `contract` declares of its values when known.
    pub fn of_output(slot_type: &'a SlotType, contract: Option<&'a OutputSlotContract>) -> Self {
        let Some(simple) = contract.and_then(OutputSlotContract::simple) else {
            return Self::new(slot_type);
        };
        Self {
            domain: simple.domain.as_ref(),
            options: &simple.options,
            ..Self::new(slot_type)
        }
    }
}

impl QuickFix {
    /// For a user: what it would insert.
    pub fn label(self) -> &'static str {
        match self {
            QuickFix::SampleImage => "a Sample Image node",
            QuickFix::AverageColor => "an Average Colour node",
            QuickFix::HandleAbsence => "a node handling its absence",
        }
    }
}

/// What plugging `from` into `to` takes.
pub fn plug(from: PlugEnd<'_>, to: PlugEnd<'_>) -> Plug {
    let (SlotType::Simple(from_type), SlotType::Simple(to_type)) = (from.slot_type, to.slot_type)
    else {
        return plug_bundles(from.slot_type, to.slot_type);
    };
    // An Enum only plugs into one that has every option it can send.
    if *from_type.kind() == TypeKind::Enum
        && *to_type.kind() == TypeKind::Enum
        && from
            .options
            .iter()
            .any(|option| !to.options.contains(option))
    {
        return Plug::Refused(vec![]);
    }
    if from_type.shape() != Shape::Single && to_type.shape() == Shape::Single {
        return Plug::Refused(match (from_type.shape(), from_type.kind()) {
            (Shape::Image, TypeKind::Color | TypeKind::SdrColor) => {
                vec![QuickFix::SampleImage, QuickFix::AverageColor]
            }
            (Shape::Image, _) => vec![QuickFix::SampleImage],
            (Shape::Buffer | Shape::Volume | Shape::Single, _) => vec![],
        });
    }
    let Some(mut conversion) = type_conversion(from_type, to_type, to.alpha_removal) else {
        return Plug::Refused(vec![]);
    };
    if from_type.wrappers().optional && !to_type.wrappers().optional {
        return Plug::Refused(vec![QuickFix::HandleAbsence]);
    }
    // The one place a range is enforced, whatever the kinds: a kind's own
    // restriction (`Normalized` in [0, 1]) is its domain too.
    if let Some(target) = to
        .domain
        .copied()
        .or_else(|| Domain::of_kind(to_type.kind()))
        && !target.contains(&source_range(from_type, from.domain))
    {
        conversion.domain = Some(DomainFit::default());
    }
    Plug::Allowed(conversion)
}

/// A Bundle plugs into one whose every member it has (`SlotType::is_subtype_of`).
fn plug_bundles(from: &SlotType, to: &SlotType) -> Plug {
    if from == to {
        Plug::Allowed(Conversion::default())
    } else if from.is_subtype_of(to) {
        Plug::Allowed(Conversion {
            kind: Some(KindConversion::Subtype),
            ..Conversion::default()
        })
    } else if from.clone().optional() == to.clone().optional() {
        Plug::Refused(vec![QuickFix::HandleAbsence])
    } else {
        Plug::Refused(vec![])
    }
}

/// The values a source can send: the domain it declares, or its kind's. A
/// kind with no domain sends anything once read as a number (an HDR colour's
/// luminance), except an SDR colour, whose channels are in [0, 1].
fn source_range(slot_type: &SimpleType, declared: Option<&Domain>) -> Domain {
    let kind = slot_type.kind();
    declared
        .copied()
        .or_else(|| Domain::of_kind(kind))
        .unwrap_or(if kind.is_subkind_of(&TypeKind::SdrColor) {
            Domain::UNIT
        } else {
            Domain::UNBOUNDED
        })
}

/// The conversion between the two types alone, wrappers aside from
/// optional, its alpha step defaulting to `alpha_removal` where the target
/// composites; `None` when there is no sensible one.
fn type_conversion(
    from: &SimpleType,
    to: &SimpleType,
    alpha_removal: AlphaRemoval,
) -> Option<Conversion> {
    if from == to {
        return Some(Conversion::default());
    }
    if from.is_subtype_of(to) {
        return Some(Conversion {
            kind: Some(KindConversion::Subtype),
            ..Conversion::default()
        });
    }
    if (from.wrappers().maybe_infinite && !to.wrappers().maybe_infinite)
        || !from.shape().fits_into(to.shape())
    {
        return None;
    }
    let kind = if from.kind() == to.kind() {
        None
    } else if from.kind().is_subkind_of(to.kind()) {
        Some(KindConversion::Subtype)
    } else {
        kind_conversion(from.kind(), to.kind())?
    };
    Some(Conversion {
        kind,
        alpha: alpha_step(from, to, alpha_removal),
        domain: None,
    })
}

/// A colour with alpha into a slot without loses it as the reader declares,
/// one of a kind no backdrop means anything to always dropping it.
fn alpha_step(
    from: &SimpleType,
    to: &SimpleType,
    alpha_removal: AlphaRemoval,
) -> Option<AlphaRemoval> {
    if !from.wrappers().with_alpha || to.wrappers().with_alpha {
        return None;
    }
    let composites = matches!(
        to.kind(),
        TypeKind::Color | TypeKind::SdrColor | TypeKind::Number | TypeKind::Normalized
    );
    Some(if composites {
        alpha_removal
    } else {
        AlphaRemoval::Drop
    })
}

/// The reading between two kinds neither of which is a subkind of the
/// other, at its default: `Some(None)` when the value plugs as is and only
/// its range needs enforcing, which the domain fit does; `None` when no
/// reading makes sense. A kind reaching an entry through a subkind
/// (`Integer` into `Normalized`, through `Number`) takes that entry.
fn kind_conversion(from: &TypeKind, to: &TypeKind) -> Option<Option<KindConversion>> {
    let reaches = |kind: TypeKind| from.is_subkind_of(&kind);
    let conversion = match to {
        TypeKind::Number if reaches(TypeKind::Normalized) => {
            KindConversion::NormalizedToNumber(NormalizedToNumber::default())
        }
        TypeKind::Number | TypeKind::Normalized
            if reaches(TypeKind::Color) && !reaches(TypeKind::Number) =>
        {
            KindConversion::ColorToNumber(ColorToNumber::default())
        }
        TypeKind::Normalized if reaches(TypeKind::Number) => return Some(None),
        TypeKind::Integer if reaches(TypeKind::Number) => {
            KindConversion::NumberToInteger(Rounding::default())
        }
        TypeKind::SdrColor if reaches(TypeKind::Color) => {
            KindConversion::ColorToSdrColor(ColorToSdrColor::default())
        }
        TypeKind::Number if reaches(TypeKind::Duration) => {
            KindConversion::DurationToNumber(TimeUnit::default())
        }
        TypeKind::Number if reaches(TypeKind::TimePoint) => {
            KindConversion::TimePointToNumber(TimeUnit::default())
        }
        TypeKind::Number if reaches(TypeKind::Frequency) => {
            KindConversion::FrequencyToNumber(FrequencyUnit::default())
        }
        TypeKind::ImageSize if reaches(TypeKind::Size2D) => {
            KindConversion::Size2DToImageSize(Rounding::default())
        }
        _ => return None,
    };
    Some(Some(conversion))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Backdrop;

    fn single(kind: TypeKind) -> SlotType {
        SlotType::single(kind)
    }

    fn plugged(from: TypeKind, to: TypeKind) -> Plug {
        plug(PlugEnd::new(&single(from)), PlugEnd::new(&single(to)))
    }

    fn allowed(plug: Plug) -> Conversion {
        match plug {
            Plug::Allowed(conversion) => conversion,
            Plug::Refused(fixes) => panic!("refused, with {fixes:?}"),
        }
    }

    fn kind_of(plug: Plug) -> Option<KindConversion> {
        allowed(plug).kind
    }

    fn with_domain(domain: DomainFit) -> Conversion {
        Conversion {
            domain: Some(domain),
            ..Conversion::default()
        }
    }

    #[test]
    fn the_same_type_plugs_with_no_conversion() {
        assert_eq!(
            plugged(TypeKind::Number, TypeKind::Number),
            Plug::Allowed(Conversion::default())
        );
    }

    #[test]
    fn a_subtype_plugs_without_asking() {
        for (from, to) in [
            (TypeKind::Integer, TypeKind::Number),
            (TypeKind::Normalized, TypeKind::Color),
        ] {
            let conversion = allowed(plugged(from, to));
            assert_eq!(conversion.kind, Some(KindConversion::Subtype));
            assert!(conversion.is_implicit());
        }
    }

    /// Two enums of one kind are told apart by their options: a text
    /// alignment does not plug into a resize placement.
    #[test]
    fn an_enum_plugs_only_into_one_with_all_its_options() {
        let option = |id: &str| OptionId::new(id).unwrap();
        let mode = single(TypeKind::Enum);
        let fast = [option("fast")];
        let fast_or_slow = [option("fast"), option("slow")];
        let left = [option("left")];
        let plugged = |from: &[OptionId], to: &[OptionId]| {
            plug(
                PlugEnd {
                    options: from,
                    ..PlugEnd::new(&mode)
                },
                PlugEnd {
                    options: to,
                    ..PlugEnd::new(&mode)
                },
            )
        };
        assert_eq!(
            plugged(&fast, &fast_or_slow),
            Plug::Allowed(Conversion::default())
        );
        assert_eq!(plugged(&fast_or_slow, &fast), Plug::Refused(vec![]));
        assert_eq!(plugged(&left, &fast), Plug::Refused(vec![]));
    }

    /// The default reading of each plug that has several.
    #[test]
    fn a_plug_with_several_readings_asks_with_a_default() {
        assert_eq!(
            kind_of(plugged(TypeKind::Normalized, TypeKind::Number)),
            Some(KindConversion::NormalizedToNumber(NormalizedToNumber::AsIs))
        );
        assert_eq!(
            allowed(plugged(TypeKind::Number, TypeKind::Normalized)),
            with_domain(DomainFit::Clamp)
        );
        assert_eq!(
            kind_of(plugged(TypeKind::Number, TypeKind::Integer)),
            Some(KindConversion::NumberToInteger(Rounding::Round))
        );
        assert_eq!(
            kind_of(plugged(TypeKind::Color, TypeKind::SdrColor)),
            Some(KindConversion::ColorToSdrColor(ColorToSdrColor::Clamp))
        );
        assert_eq!(
            allowed(plugged(TypeKind::SdrColor, TypeKind::Normalized)),
            Conversion {
                kind: Some(KindConversion::ColorToNumber(ColorToNumber::Luminance)),
                ..Conversion::default()
            }
        );
        assert_eq!(
            allowed(plugged(TypeKind::Color, TypeKind::Normalized)),
            Conversion {
                kind: Some(KindConversion::ColorToNumber(ColorToNumber::Luminance)),
                domain: Some(DomainFit::Clamp),
                ..Conversion::default()
            },
            "an HDR luminance can exceed 1"
        );
        assert_eq!(
            allowed(plugged(TypeKind::Integer, TypeKind::Normalized)),
            with_domain(DomainFit::Clamp)
        );
    }

    #[test]
    fn times_frequencies_and_sizes_are_read_in_a_unit() {
        assert_eq!(
            kind_of(plugged(TypeKind::Duration, TypeKind::Number)),
            Some(KindConversion::DurationToNumber(TimeUnit::Seconds))
        );
        assert_eq!(
            kind_of(plugged(TypeKind::TimePoint, TypeKind::Number)),
            Some(KindConversion::TimePointToNumber(TimeUnit::Seconds))
        );
        assert_eq!(
            kind_of(plugged(TypeKind::Frequency, TypeKind::Number)),
            Some(KindConversion::FrequencyToNumber(FrequencyUnit::Hertz))
        );
        assert_eq!(
            kind_of(plugged(TypeKind::Size2D, TypeKind::ImageSize)),
            Some(KindConversion::Size2DToImageSize(Rounding::Round))
        );
        assert_eq!(
            kind_of(plugged(TypeKind::ImageSize, TypeKind::Size2D)),
            Some(KindConversion::Subtype)
        );
    }

    #[test]
    fn unrelated_kinds_are_refused() {
        assert_eq!(
            plugged(TypeKind::Text, TypeKind::Number),
            Plug::Refused(vec![])
        );
    }

    #[test]
    fn an_image_into_a_single_value_offers_an_operation_instead() {
        let image = SlotType::image(TypeKind::Color);
        let refused = plug(PlugEnd::new(&image), PlugEnd::new(&single(TypeKind::Color)));
        assert_eq!(
            refused,
            Plug::Refused(vec![QuickFix::SampleImage, QuickFix::AverageColor])
        );
    }

    /// Removing alpha composites over black, unless the reader declares it
    /// drops it, as a glTF OPAQUE material does.
    #[test]
    fn removing_alpha_follows_the_reader_compositing_by_default() {
        let with_alpha = SlotType::Simple(SimpleType::single(TypeKind::Color).with_alpha());
        let color = single(TypeKind::Color);
        let alpha_of = |reader: PlugEnd<'_>| allowed(plug(PlugEnd::new(&with_alpha), reader)).alpha;
        assert_eq!(
            alpha_of(PlugEnd::new(&color)),
            Some(AlphaRemoval::CompositeOver(Backdrop::BLACK))
        );
        assert_eq!(
            alpha_of(PlugEnd {
                alpha_removal: AlphaRemoval::Drop,
                ..PlugEnd::new(&color)
            }),
            Some(AlphaRemoval::Drop)
        );
    }

    #[test]
    fn an_optional_needs_its_absence_handled_only_when_the_rest_plugs() {
        let optional = |kind| single(kind).optional();
        assert_eq!(
            plug(
                PlugEnd::new(&optional(TypeKind::Number)),
                PlugEnd::new(&single(TypeKind::Number))
            ),
            Plug::Refused(vec![QuickFix::HandleAbsence])
        );
        assert_eq!(
            plug(
                PlugEnd::new(&optional(TypeKind::Text)),
                PlugEnd::new(&single(TypeKind::Number))
            ),
            Plug::Refused(vec![])
        );
    }

    /// A clamp is only emitted where the source's domain doesn't fit.
    #[test]
    fn a_domain_that_fits_emits_no_clamp() {
        let number = single(TypeKind::Number);
        let up_to_ten = Domain::inclusive(0.0, 10.0).unwrap();
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        let end = |slot_type, domain| PlugEnd {
            domain,
            ..PlugEnd::new(slot_type)
        };
        assert_eq!(
            plug(end(&number, Some(&unit)), end(&number, Some(&up_to_ten))),
            Plug::Allowed(Conversion::default())
        );
        assert_eq!(
            plug(end(&number, None), end(&number, Some(&up_to_ten))),
            Plug::Allowed(with_domain(DomainFit::Clamp))
        );
        let normalized = single(TypeKind::Normalized);
        assert_eq!(
            plug(end(&normalized, None), end(&normalized, Some(&up_to_ten))),
            Plug::Allowed(Conversion::default()),
            "a Normalized carries [0, 1] in its kind"
        );
        let half = Domain::inclusive(0.0, 0.5).unwrap();
        assert_eq!(
            plug(end(&number, None), end(&normalized, Some(&half))),
            Plug::Allowed(with_domain(DomainFit::Clamp))
        );
    }
}
