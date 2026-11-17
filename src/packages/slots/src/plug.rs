use crate::{Domain, Shape, SlotType, TypeKind};

/// What plugging one slot into another takes in the user graph. The compiled
/// graph spells out every conversion as an explicit op either way.
#[derive(Clone, PartialEq, Debug)]
pub enum Plug {
    /// The conversions to apply in order; none when the types are the same.
    Allowed(Vec<Conversion>),
    /// Not a conversion but an operation with inputs of its own, offered as
    /// a quick fix.
    Refused(Vec<QuickFix>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Conversion {
    /// The single sensible conversion, which the user is never asked about.
    Subtype,
    /// Several readings make sense, so the user picks one on the wire.
    Policy {
        choices: Vec<Policy>,
        default: Policy,
    },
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuickFix {
    SampleImage,
    AverageColor,
    /// An Optional only plugs into something that handles its absence.
    MatchOption,
}

/// A slot's type and the domain it declares, if any.
pub type PlugEnd<'a> = (&'a SlotType, Option<&'a Domain>);

/// What plugging `from` into `to` takes.
pub fn plug(from: PlugEnd<'_>, to: PlugEnd<'_>) -> Plug {
    let ((from_type, from_domain), (to_type, to_domain)) = (from, to);
    if from_type.shape() != Shape::Single && to_type.shape() == Shape::Single {
        return Plug::Refused(match from_type.kind() {
            TypeKind::Color | TypeKind::SdrColor => {
                vec![QuickFix::SampleImage, QuickFix::AverageColor]
            }
            _ => vec![QuickFix::SampleImage],
        });
    }
    if from_type.is_optional() && !to_type.is_optional() {
        return Plug::Refused(vec![QuickFix::MatchOption]);
    }
    let Some(mut conversions) = type_conversions(from_type, to_type) else {
        return Plug::Refused(vec![]);
    };
    if let Some(to_domain) = to_domain {
        let source_domain = from_domain
            .copied()
            .unwrap_or_else(|| Domain::of_kind(from_type.kind()));
        if from_type.kind().is_numeric() && !to_domain.contains(&source_domain) {
            conversions.push(Conversion::Policy {
                choices: vec![Policy::Clamp, Policy::Wrap, Policy::Remap],
                default: Policy::Clamp,
            });
        }
    }
    Plug::Allowed(conversions)
}

/// The conversions between the two types alone, or `None` when there is no
/// sensible one.
fn type_conversions(from: &SlotType, to: &SlotType) -> Option<Vec<Conversion>> {
    if from == to {
        return Some(vec![]);
    }
    if from.is_subtype_of(to) {
        return Some(vec![Conversion::Subtype]);
    }
    if from.is_maybe_infinite() && !to.is_maybe_infinite() {
        return None;
    }
    let shape_fits =
        from.shape() == to.shape() || (from.shape() == Shape::Single && to.shape() == Shape::Image);
    if !shape_fits {
        return None;
    }
    let mut conversions = Vec::new();
    if from.has_alpha() && !to.has_alpha() {
        let composes = matches!(
            to.kind(),
            TypeKind::Color | TypeKind::SdrColor | TypeKind::Number | TypeKind::Normalized
        );
        conversions.push(if composes {
            Conversion::Policy {
                choices: vec![Policy::DropAlpha, Policy::CompositeOver],
                default: Policy::DropAlpha,
            }
        } else {
            Conversion::Policy {
                choices: vec![Policy::DropAlpha],
                default: Policy::DropAlpha,
            }
        });
    }
    if from.kind() != to.kind() && !from.kind().is_subkind_of(to.kind()) {
        conversions.push(kind_policy(from.kind(), to.kind())?);
    } else if from.kind() != to.kind() {
        conversions.push(Conversion::Subtype);
    }
    Some(conversions)
}

/// The plugs with several readings, the first choice being
/// the default. A kind reaching a table entry through a subtype (`Integer`
/// into `Normalized`, through `Number`) takes that entry.
fn kind_policy(from: &TypeKind, to: &TypeKind) -> Option<Conversion> {
    let policy = |choices: &[Policy]| {
        choices.first().map(|&default| Conversion::Policy {
            choices: choices.to_vec(),
            default,
        })
    };
    let reaches = |kind: TypeKind| from.is_subkind_of(&kind);
    match to {
        TypeKind::Number if reaches(TypeKind::Normalized) => policy(&[Policy::AsIs, Policy::Remap]),
        TypeKind::Number if reaches(TypeKind::Color) && !reaches(TypeKind::Number) => {
            policy(&[Policy::Luminance, Policy::Average])
        }
        TypeKind::Normalized if reaches(TypeKind::SdrColor) && !reaches(TypeKind::Normalized) => {
            policy(&[Policy::Luminance, Policy::Average])
        }
        TypeKind::Normalized if reaches(TypeKind::Number) => {
            policy(&[Policy::Clamp, Policy::Wrap, Policy::Remap])
        }
        TypeKind::Integer if reaches(TypeKind::Number) => policy(&[Policy::Round, Policy::Floor]),
        TypeKind::SdrColor if reaches(TypeKind::Color) => policy(&[Policy::Clamp, Policy::Tonemap]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single(kind: TypeKind) -> SlotType {
        SlotType::single(kind)
    }

    fn plugged(from: TypeKind, to: TypeKind) -> Plug {
        plug((&single(from), None), (&single(to), None))
    }

    fn default_policy(plug: &Plug) -> Option<Policy> {
        match plug {
            Plug::Allowed(conversions) => {
                conversions.iter().find_map(|conversion| match conversion {
                    Conversion::Policy { default, .. } => Some(*default),
                    Conversion::Subtype => None,
                })
            }
            Plug::Refused(_) => None,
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

    /// The default reading of each plug that has several.
    #[test]
    fn a_plug_with_several_readings_asks_with_a_default() {
        assert_eq!(
            default_policy(&plugged(TypeKind::Normalized, TypeKind::Number)),
            Some(Policy::AsIs)
        );
        assert_eq!(
            default_policy(&plugged(TypeKind::Number, TypeKind::Normalized)),
            Some(Policy::Clamp)
        );
        assert_eq!(
            default_policy(&plugged(TypeKind::Number, TypeKind::Integer)),
            Some(Policy::Round)
        );
        assert_eq!(
            default_policy(&plugged(TypeKind::Color, TypeKind::SdrColor)),
            Some(Policy::Clamp)
        );
        assert_eq!(
            default_policy(&plugged(TypeKind::SdrColor, TypeKind::Normalized)),
            Some(Policy::Luminance)
        );
        assert_eq!(
            default_policy(&plugged(TypeKind::Integer, TypeKind::Normalized)),
            Some(Policy::Clamp)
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
        let refused = plug((&image, None), (&single(TypeKind::Color), None));
        assert_eq!(
            refused,
            Plug::Refused(vec![QuickFix::SampleImage, QuickFix::AverageColor])
        );
    }

    #[test]
    fn dropping_alpha_is_a_policy() {
        let with_alpha = single(TypeKind::Color).with_alpha().unwrap();
        let plugged = plug((&with_alpha, None), (&single(TypeKind::Color), None));
        assert_eq!(default_policy(&plugged), Some(Policy::DropAlpha));
    }

    #[test]
    fn an_optional_needs_its_absence_handled() {
        let optional = single(TypeKind::Number).optional();
        assert_eq!(
            plug((&optional, None), (&single(TypeKind::Number), None)),
            Plug::Refused(vec![QuickFix::MatchOption])
        );
    }

    /// A clamp is only emitted where the source's domain doesn't fit.
    #[test]
    fn a_domain_that_fits_emits_no_clamp() {
        let number = single(TypeKind::Number);
        let up_to_ten = Domain::inclusive(0.0, 10.0);
        let unit = Domain::inclusive(0.0, 1.0);
        assert_eq!(
            plug((&number, Some(&unit)), (&number, Some(&up_to_ten))),
            Plug::Allowed(vec![])
        );
        assert_eq!(
            default_policy(&plug((&number, None), (&number, Some(&up_to_ten)))),
            Some(Policy::Clamp)
        );
        let normalized = single(TypeKind::Normalized);
        assert_eq!(
            plug((&normalized, None), (&normalized, Some(&up_to_ten))),
            Plug::Allowed(vec![]),
            "a Normalized carries [0, 1] in its kind"
        );
    }
}
