use crate::{Domain, OptionId, Shape, SimpleType, SlotType, TypeKind};

/// What plugging one slot into another takes in the user graph. The compiled
/// graph spells out every conversion as an explicit op either way.
#[derive(Clone, PartialEq, Debug)]
pub enum Plug {
    /// The conversions to apply in order; none when the types are the same.
    Allowed(Vec<Conversion>),
    /// No plug: the operations that could bridge it, possibly none.
    Refused(Vec<QuickFix>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Conversion {
    /// The single sensible conversion, which the user is never asked about.
    Subtype,
    /// Several readings make sense, so the user picks one on the wire; the
    /// first is the default.
    Choice(Vec<Policy>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    AsIs,
    /// Maps a range the wire owns onto the target's.
    Remap,
    Clamp,
    Wrap,
    Round,
    Floor,
    Tonemap,
    DropAlpha,
    CompositeOver,
    Luminance,
    Average,
}

/// A node inserted to bridge what no conversion can: an operation with
/// inputs of its own, not a reading of the value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuickFix {
    SampleImage,
    AverageColor,
    /// An Optional only plugs into something that handles its absence.
    HandleAbsence,
}

/// A slot's type, the domain it declares if any, and its options if an Enum.
pub type PlugEnd<'a> = (&'a SlotType, Option<&'a Domain>, &'a [OptionId]);

impl Conversion {
    /// The policy the wire starts with, for a choice.
    pub fn default_policy(&self) -> Option<Policy> {
        match self {
            Conversion::Subtype => None,
            Conversion::Choice(choices) => choices.first().copied(),
        }
    }
}

/// What plugging `from` into `to` takes.
pub fn plug(
    (from, from_domain, from_options): PlugEnd<'_>,
    (to, to_domain, to_options): PlugEnd<'_>,
) -> Plug {
    let (SlotType::Simple(from_type), SlotType::Simple(to_type)) = (from, to) else {
        return plug_bundles(from, to);
    };
    // An Enum only plugs into one that has every option it can send.
    if *from_type.kind() == TypeKind::Enum
        && *to_type.kind() == TypeKind::Enum
        && from_options
            .iter()
            .any(|option| !to_options.contains(option))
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
    let Some(mut conversions) = type_conversions(from_type, to_type) else {
        return Plug::Refused(vec![]);
    };
    if from_type.wrappers().optional && !to_type.wrappers().optional {
        return Plug::Refused(vec![QuickFix::HandleAbsence]);
    }
    // The one place a range is enforced, whatever the kinds: a kind's own
    // restriction (`Normalized` in [0, 1]) is its domain too.
    if let Some(target) = to_domain
        .copied()
        .or_else(|| Domain::of_kind(to_type.kind()))
        && !target.contains(&source_range(from_type, from_domain))
    {
        conversions.push(Conversion::Choice(vec![
            Policy::Clamp,
            Policy::Wrap,
            Policy::Remap,
        ]));
    }
    Plug::Allowed(conversions)
}

/// A Bundle plugs only into itself, until Bundles match by their members.
fn plug_bundles(from: &SlotType, to: &SlotType) -> Plug {
    if from == to {
        Plug::Allowed(vec![])
    } else if from.is_subtype_of(to) {
        Plug::Allowed(vec![Conversion::Subtype])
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

/// The conversions between the two types alone, wrappers aside from
/// optional, or `None` when there is no sensible one.
fn type_conversions(from: &SimpleType, to: &SimpleType) -> Option<Vec<Conversion>> {
    if from == to {
        return Some(vec![]);
    }
    if from.is_subtype_of(to) {
        return Some(vec![Conversion::Subtype]);
    }
    if (from.wrappers().maybe_infinite && !to.wrappers().maybe_infinite)
        || !from.shape().fits_into(to.shape())
    {
        return None;
    }
    let mut conversions: Vec<Conversion> = alpha_conversion(from, to).into_iter().collect();
    if from.kind() != to.kind() {
        if from.kind().is_subkind_of(to.kind()) {
            conversions.push(Conversion::Subtype);
        } else {
            let choices = kind_choices(from.kind(), to.kind())?;
            if !choices.is_empty() {
                conversions.push(Conversion::Choice(choices));
            }
        }
    }
    Some(conversions)
}

fn alpha_conversion(from: &SimpleType, to: &SimpleType) -> Option<Conversion> {
    if !from.wrappers().with_alpha || to.wrappers().with_alpha {
        return None;
    }
    let composes = matches!(
        to.kind(),
        TypeKind::Color | TypeKind::SdrColor | TypeKind::Number | TypeKind::Normalized
    );
    Some(Conversion::Choice(if composes {
        vec![Policy::DropAlpha, Policy::CompositeOver]
    } else {
        vec![Policy::DropAlpha]
    }))
}

/// The readings between two kinds neither of which is a subkind of the other,
/// the first being the default: none when the value plugs as is and only its
/// range needs enforcing, which the domain check does; `None` when no reading
/// makes sense. A kind reaching an entry through a subkind (`Integer` into
/// `Normalized`, through `Number`) takes that entry.
fn kind_choices(from: &TypeKind, to: &TypeKind) -> Option<Vec<Policy>> {
    let reaches = |kind: TypeKind| from.is_subkind_of(&kind);
    let choices = match to {
        TypeKind::Number if reaches(TypeKind::Normalized) => vec![Policy::AsIs, Policy::Remap],
        TypeKind::Number | TypeKind::Normalized
            if reaches(TypeKind::Color) && !reaches(TypeKind::Number) =>
        {
            vec![Policy::Luminance, Policy::Average]
        }
        TypeKind::Normalized if reaches(TypeKind::Number) => vec![],
        TypeKind::Integer if reaches(TypeKind::Number) => vec![Policy::Round, Policy::Floor],
        TypeKind::SdrColor if reaches(TypeKind::Color) => vec![Policy::Clamp, Policy::Tonemap],
        _ => return None,
    };
    Some(choices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single(kind: TypeKind) -> SlotType {
        SlotType::single(kind).unwrap()
    }

    fn plugged(from: TypeKind, to: TypeKind) -> Plug {
        plug((&single(from), None, &[]), (&single(to), None, &[]))
    }

    fn default_policies(plug: &Plug) -> Vec<Policy> {
        match plug {
            Plug::Allowed(conversions) => conversions
                .iter()
                .filter_map(Conversion::default_policy)
                .collect(),
            Plug::Refused(_) => vec![],
        }
    }

    #[test]
    fn the_same_type_plugs_with_no_conversion() {
        assert_eq!(
            plugged(TypeKind::Number, TypeKind::Number),
            Plug::Allowed(vec![])
        );
    }

    #[test]
    fn a_subtype_plugs_without_asking() {
        assert_eq!(
            plugged(TypeKind::Integer, TypeKind::Number),
            Plug::Allowed(vec![Conversion::Subtype])
        );
        assert_eq!(
            plugged(TypeKind::Normalized, TypeKind::Color),
            Plug::Allowed(vec![Conversion::Subtype])
        );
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
        let plugged =
            |from: &[OptionId], to: &[OptionId]| plug((&mode, None, from), (&mode, None, to));
        assert_eq!(plugged(&fast, &fast_or_slow), Plug::Allowed(vec![]));
        assert_eq!(plugged(&fast_or_slow, &fast), Plug::Refused(vec![]));
        assert_eq!(plugged(&left, &fast), Plug::Refused(vec![]));
    }

    /// The default reading of each plug that has several.
    #[test]
    fn a_plug_with_several_readings_asks_with_a_default() {
        let default = |from, to| default_policies(&plugged(from, to));
        assert_eq!(
            default(TypeKind::Normalized, TypeKind::Number),
            [Policy::AsIs]
        );
        assert_eq!(
            default(TypeKind::Number, TypeKind::Normalized),
            [Policy::Clamp]
        );
        assert_eq!(
            default(TypeKind::Number, TypeKind::Integer),
            [Policy::Round]
        );
        assert_eq!(
            default(TypeKind::Color, TypeKind::SdrColor),
            [Policy::Clamp]
        );
        assert_eq!(
            default(TypeKind::SdrColor, TypeKind::Normalized),
            [Policy::Luminance]
        );
        assert_eq!(
            default(TypeKind::Color, TypeKind::Normalized),
            [Policy::Luminance, Policy::Clamp],
            "an HDR luminance can exceed 1"
        );
        assert_eq!(
            default(TypeKind::Integer, TypeKind::Normalized),
            [Policy::Clamp]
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
        let image = SlotType::image(TypeKind::Color).unwrap();
        let refused = plug((&image, None, &[]), (&single(TypeKind::Color), None, &[]));
        assert_eq!(
            refused,
            Plug::Refused(vec![QuickFix::SampleImage, QuickFix::AverageColor])
        );
    }

    #[test]
    fn dropping_alpha_is_a_policy() {
        let with_alpha =
            SlotType::Simple(SimpleType::single(TypeKind::Color).unwrap().with_alpha());
        let plugged = plug(
            (&with_alpha, None, &[]),
            (&single(TypeKind::Color), None, &[]),
        );
        assert_eq!(default_policies(&plugged), [Policy::DropAlpha]);
    }

    #[test]
    fn an_optional_needs_its_absence_handled_only_when_the_rest_plugs() {
        let optional = |kind| single(kind).optional();
        assert_eq!(
            plug(
                (&optional(TypeKind::Number), None, &[]),
                (&single(TypeKind::Number), None, &[])
            ),
            Plug::Refused(vec![QuickFix::HandleAbsence])
        );
        assert_eq!(
            plug(
                (&optional(TypeKind::Text), None, &[]),
                (&single(TypeKind::Number), None, &[])
            ),
            Plug::Refused(vec![])
        );
    }

    /// A clamp is only emitted where the source's domain doesn't fit, and
    /// only once.
    #[test]
    fn a_domain_that_fits_emits_no_clamp() {
        let number = single(TypeKind::Number);
        let up_to_ten = Domain::inclusive(0.0, 10.0).unwrap();
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        assert_eq!(
            plug(
                (&number, Some(&unit), &[]),
                (&number, Some(&up_to_ten), &[])
            ),
            Plug::Allowed(vec![])
        );
        assert_eq!(
            default_policies(&plug(
                (&number, None, &[]),
                (&number, Some(&up_to_ten), &[])
            )),
            [Policy::Clamp]
        );
        let normalized = single(TypeKind::Normalized);
        assert_eq!(
            plug(
                (&normalized, None, &[]),
                (&normalized, Some(&up_to_ten), &[])
            ),
            Plug::Allowed(vec![]),
            "a Normalized carries [0, 1] in its kind"
        );
        let half = Domain::inclusive(0.0, 0.5).unwrap();
        assert_eq!(
            default_policies(&plug((&number, None, &[]), (&normalized, Some(&half), &[]))),
            [Policy::Clamp]
        );
    }
}
