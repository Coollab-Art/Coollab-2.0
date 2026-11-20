use crate::{AlphaRemoval, Bound, Domain};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::mem::discriminant;

/// What a wire does to what it carries, beyond passing it on: three
/// independent parts, each present only where the two slots need it, and
/// each carrying only its own choices, so an invalid pair can't be written.
/// `plug` answers with one holding each part's default; a wire stores the one
/// the user chose. Applied in order: the alpha step, the kind conversion,
/// the domain fit.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Conversion {
    /// `None` between two slots of one kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<KindConversion>,
    /// When a colour with alpha goes into a slot without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaRemoval>,
    /// When what arrives can leave the target's domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<DomainFit>,
}

/// A value of one kind read as another: one variant per pair of kinds, each
/// with only its own choices, the first one listed being the default.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum KindConversion {
    /// The single sensible conversion, which the user is never asked about
    /// (`SlotType::is_subtype_of`).
    Subtype,
    /// Into the kind a shader stores it as, though it is no subtype (a date
    /// in a `vec4`, an enum in an `int`): inserted by the compiler alone for
    /// a uniform field, never offered on a wire.
    Stored,
    NumberToInteger(Rounding),
    NormalizedToNumber(NormalizedToNumber),
    ColorToSdrColor(ColorToSdrColor),
    /// A colour, SDR or not, read as one number.
    ColorToNumber(ColorToNumber),
    DurationToNumber(TimeUnit),
    TimePointToNumber(TimeUnit),
    FrequencyToNumber(FrequencyUnit),
    /// Each axis rounded, then at least 1.
    Size2DToImageSize(Rounding),
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum Rounding {
    #[default]
    Round,
    Floor,
    Ceil,
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum NormalizedToNumber {
    /// 0.7 stays 0.7.
    #[default]
    AsIs,
    /// [0, 1] mapped onto a range the wire owns, copied from the target's
    /// soft range when chosen, edited on the wire from then on.
    Remap(ValueRange),
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum ColorToSdrColor {
    #[default]
    Clamp,
    /// ACES fitted (Stephen Hill's fit of the RRT and ODT), in linear light.
    // TODO(Color) other tonemap operators, as a parameter of this one.
    Tonemap,
}

/// Read in linear light.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum ColorToNumber {
    /// Rec. 709's.
    #[default]
    Luminance,
    Average,
}

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum TimeUnit {
    #[default]
    Seconds,
    Milliseconds,
    Minutes,
    /// Beats at a tempo, in beats per minute, which the wire owns.
    Beats(Tempo),
}

/// Beats per minute. Compared and hashed by its bits.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Tempo(pub f64);

#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum FrequencyUnit {
    #[default]
    Hertz,
    /// Beats per minute: 60 per hertz.
    Bpm,
}

/// How a value is brought into the target's domain.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum DomainFit {
    #[default]
    Clamp,
    /// Around the domain, as a phase wraps: only into a bounded one.
    Wrap,
    /// A range the wire owns mapped linearly onto the domain: only a bounded
    /// one. A remap owns its range.
    Remap(ValueRange),
}

/// A fit and the domain it fits into: what a conversion op carries, the
/// domain being the target's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct FitToDomain {
    pub fit: DomainFit,
    pub domain: Domain,
}

/// The span `min..=max` of a remap. Compared and hashed by its bits.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ValueRange {
    pub min: f64,
    pub max: f64,
}

impl Conversion {
    /// Whether it does nothing the compiler could not insert by itself: no
    /// part but a subtype's, which `insert_conversions` inserts.
    pub fn is_implicit(&self) -> bool {
        matches!(self.kind, None | Some(KindConversion::Subtype))
            && self.alpha.is_none()
            && self.domain.is_none()
    }

    /// `stored`, where a wire whose conversion `self` is the default of
    /// still offers it, else `self`; and whether `stored` fell back: its types
    /// changed since it was chosen. The fit must suit `target`, the target's
    /// domain.
    pub fn stored_or_default(
        self,
        stored: Option<&Conversion>,
        target: Option<&Domain>,
    ) -> (Conversion, bool) {
        let Some(stored) = stored else {
            return (self, false);
        };
        let same_shape = |left: Option<_>, right: Option<_>| match (left, right) {
            (Some(left), Some(right)) => discriminant(left) == discriminant(right),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        let fit_suits = stored
            .domain
            .is_none_or(|fit| target.is_some_and(|domain| fit.suits(domain)));
        let offered = same_shape(self.kind.as_ref(), stored.kind.as_ref())
            && self.alpha.is_some() == stored.alpha.is_some()
            && self.domain.is_some() == stored.domain.is_some()
            && fit_suits;
        if offered {
            (*stored, false)
        } else {
            (self, true)
        }
    }
}

impl DomainFit {
    /// Whether it can fit into `domain`: a wrap and a remap need both ends.
    pub fn suits(&self, domain: &Domain) -> bool {
        match self {
            DomainFit::Clamp => true,
            DomainFit::Wrap | DomainFit::Remap(_) => domain.is_bounded(),
        }
    }
}

impl FitToDomain {
    /// `value` fitted into the domain; for an integer, wrapped among the
    /// whole values the domain holds and rounded once remapped.
    pub fn fitted(&self, value: f64, is_integer: bool) -> f64 {
        let (min, max) = (
            bound_value(self.domain.min()),
            bound_value(self.domain.max()),
        );
        let fitted = match self.fit {
            DomainFit::Clamp => clamped(value, self.domain.min(), self.domain.max()),
            DomainFit::Wrap => match (min, max) {
                (Some(min), Some(max)) => {
                    let period = if is_integer {
                        max - min + 1.
                    } else {
                        max - min
                    };
                    if period > 0. {
                        min + (value - min).rem_euclid(period)
                    } else {
                        min
                    }
                }
                _ => clamped(value, self.domain.min(), self.domain.max()),
            },
            DomainFit::Remap(range) => match (min, max) {
                (Some(min), Some(max)) => range.remapped_onto(value, min, max),
                _ => clamped(value, self.domain.min(), self.domain.max()),
            },
        };
        if is_integer { fitted.round() } else { fitted }
    }
}

impl ValueRange {
    /// `value`, a point of `self`, at the same place in `min..=max`: `min`
    /// when `self` is a single point.
    pub fn remapped_onto(&self, value: f64, min: f64, max: f64) -> f64 {
        let span = self.max - self.min;
        if span == 0. {
            return min;
        }
        min + (value - self.min) / span * (max - min)
    }

    fn bits(&self) -> [u64; 2] {
        [self.min.to_bits(), self.max.to_bits()]
    }
}

fn bound_value(bound: Bound) -> Option<f64> {
    match bound {
        Bound::Unbounded => None,
        Bound::Inclusive(value) | Bound::Exclusive(value) => Some(value),
    }
}

/// An excluded upper bound clamps to the value just below it, an excluded
/// lower one just above.
fn clamped(value: f64, min: Bound, max: Bound) -> f64 {
    let above_min = match min {
        Bound::Unbounded => value,
        Bound::Inclusive(min) => value.max(min),
        Bound::Exclusive(min) => value.max(min.next_up()),
    };
    match max {
        Bound::Unbounded => above_min,
        Bound::Inclusive(max) => above_min.min(max),
        Bound::Exclusive(max) => above_min.min(max.next_down()),
    }
}

impl PartialEq for ValueRange {
    fn eq(&self, other: &Self) -> bool {
        self.bits() == other.bits()
    }
}

impl Eq for ValueRange {}

impl Hash for ValueRange {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.bits().hash(hasher);
    }
}

impl PartialEq for Tempo {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Tempo {}

impl Hash for Tempo {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.0.to_bits().hash(hasher);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(fit: DomainFit, min: f64, max: f64) -> FitToDomain {
        FitToDomain {
            fit,
            domain: Domain::inclusive(min, max).unwrap(),
        }
    }

    #[test]
    fn a_remap_maps_its_bounds_onto_the_domain_s() {
        let remap = fit(DomainFit::Remap(ValueRange { min: -1., max: 1. }), 2., 6.);
        assert_eq!(remap.fitted(-1., false), 2.);
        assert_eq!(remap.fitted(0., false), 4.);
        assert_eq!(remap.fitted(1., false), 6.);
    }

    /// A negative value wraps from the top, as a phase does, not
    /// mirrored around 0 as `%` would.
    #[test]
    fn a_negative_value_wraps_from_the_top() {
        let wrap = fit(DomainFit::Wrap, 0., 1.);
        assert!((wrap.fitted(-0.25, false) - 0.75).abs() < 1e-12);
        assert!((wrap.fitted(1.25, false) - 0.25).abs() < 1e-12);
        let whole = fit(DomainFit::Wrap, 0., 9.);
        assert_eq!(whole.fitted(-1., true), 9., "an integer wraps among 0..=9");
        assert_eq!(whole.fitted(10., true), 0.);
    }

    #[test]
    fn a_clamp_stays_inside_an_excluded_bound() {
        let phase = FitToDomain {
            fit: DomainFit::Clamp,
            domain: Domain::new(Bound::Inclusive(0.), Bound::Exclusive(1.)).unwrap(),
        };
        let clamped = phase.fitted(3., false);
        assert!(clamped < 1. && clamped > 0.99);
        assert_eq!(phase.fitted(-3., false), 0.);
    }

    /// A choice stored on a wire survives while the wire still offers it,
    /// and falls back to the default once its types change.
    #[test]
    fn a_stored_choice_falls_back_once_no_longer_offered() {
        let rounding = |rounding| Conversion {
            kind: Some(KindConversion::NumberToInteger(rounding)),
            ..Conversion::default()
        };
        let default = rounding(Rounding::Round);
        let floor = rounding(Rounding::Floor);
        assert_eq!(
            default.stored_or_default(Some(&floor), None),
            (floor, false)
        );
        let remap = Conversion {
            kind: Some(KindConversion::NormalizedToNumber(NormalizedToNumber::AsIs)),
            ..Conversion::default()
        };
        assert_eq!(
            default.stored_or_default(Some(&remap), None),
            (default, true)
        );
        assert_eq!(default.stored_or_default(None, None), (default, false));
    }

    #[test]
    fn a_wrap_falls_back_into_a_domain_open_at_one_end() {
        let clamp = Conversion {
            domain: Some(DomainFit::Clamp),
            ..Conversion::default()
        };
        let wrap = Conversion {
            domain: Some(DomainFit::Wrap),
            ..Conversion::default()
        };
        let unit = Domain::UNIT;
        assert_eq!(
            clamp.stored_or_default(Some(&wrap), Some(&unit)),
            (wrap, false)
        );
        assert_eq!(
            clamp.stored_or_default(Some(&wrap), Some(&Domain::NON_NEGATIVE)),
            (clamp, true)
        );
    }

    /// A wire's conversion is saved in a project: its form must not move.
    #[test]
    fn a_conversion_reads_back_as_it_was_written() {
        let conversion = Conversion {
            kind: Some(KindConversion::DurationToNumber(TimeUnit::Beats(Tempo(
                120.,
            )))),
            alpha: Some(AlphaRemoval::Drop),
            domain: Some(DomainFit::Remap(ValueRange { min: 2., max: 5. })),
        };
        let json = serde_json::to_string(&conversion).unwrap();
        assert_eq!(
            serde_json::from_str::<Conversion>(&json).unwrap(),
            conversion
        );
        assert_eq!(
            serde_json::from_str::<Conversion>("{}").unwrap(),
            Conversion::default()
        );
    }
}
