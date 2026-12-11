use crate::{Bound, Domain, ValueType};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, internal_error, user_error};

/// How a value is brought into a [`FitTarget`]. See `318-Percentages of a Range.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Fit {
    /// Left out of it: 1.2 read as 120% of a percentage's range. Only into a soft range.
    AsIs,
    Clamp,
    /// Around it, as a phase wraps: only into a bounded one.
    Wrap,
    /// A range the wire owns mapped linearly onto it: only a bounded one. A remap owns its range.
    Remap(ValueRange),
}

/// What a wire's [`Fit`] brings what it carries into.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FitTarget {
    /// A hard limit: the domain the input declares, or its ValueType's, outside which a value
    /// would be useless. Never left as is, even into a percentage: clamped, or wrapped round a
    /// cycle, by default.
    Domain(Domain),
    /// The range of the percentage or the opacity a value that is neither is read as
    /// ([`ValueType::fraction_range`]): a soft range, which a percentage may leave (1.2 is
    /// 120%), so left as is by default.
    FractionRange(ValueRange),
}

/// A finite span `min..=max`: a remap's, or a soft range with both ends.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ValueRange {
    pub min: FloatBits<f64>,
    pub max: FloatBits<f64>,
}

/// `value * scale + offset`: a remap, worked out once for every reader.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Affine {
    pub scale: FloatBits<f64>,
    pub offset: FloatBits<f64>,
}

/// A fit resolved against the domain or the range it fits into, its numbers worked out once: what
/// a value's conversion and a function's, value by value, both apply.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ResolvedFit {
    /// Into `min..=max`, an open end infinite.
    Clamp {
        min: FloatBits<f64>,
        max: FloatBits<f64>,
    },
    /// Around `start..start + period`.
    Wrap {
        start: FloatBits<f64>,
        period: FloatBits<f64>,
    },
    /// A range mapped onto the domain.
    Remap(Affine),
}

impl Fit {
    /// What brings a value into `domain` unless someone chose otherwise (a
    /// wire's author): a wrap round a cycle, a clamp into anything else.
    pub fn default_for(domain: &Domain) -> Self {
        if domain.is_periodic() {
            Fit::Wrap
        } else {
            Fit::Clamp
        }
    }

    /// Whether it can fit into `target`: as is only into a soft range, a wrap and a remap into
    /// one with both ends.
    pub fn fits_into(&self, target: &FitTarget) -> bool {
        match (self, target) {
            (Fit::AsIs, FitTarget::FractionRange(_)) | (Fit::Clamp, _) => true,
            (Fit::AsIs, FitTarget::Domain(_)) => false,
            (Fit::Wrap | Fit::Remap(_), FitTarget::Domain(domain)) => domain.is_bounded(),
            (Fit::Wrap | Fit::Remap(_), FitTarget::FractionRange(_)) => true,
        }
    }

    /// Every fit into `target`, a remap's from `remap_from`.
    pub fn choices_into(target: &FitTarget, remap_from: ValueRange) -> Vec<Fit> {
        [Fit::AsIs, Fit::Clamp, Fit::Wrap, Fit::Remap(remap_from)]
            .into_iter()
            .filter(|fit| fit.fits_into(target))
            .collect()
    }
}

impl FitTarget {
    /// What brings a value into it unless the wire's author chose otherwise: as is into a soft
    /// range, else [`Fit::default_for`] its domain.
    pub fn default_fit(&self) -> Fit {
        match self {
            FitTarget::Domain(domain) => Fit::default_for(domain),
            FitTarget::FractionRange(_) => Fit::AsIs,
        }
    }

    /// Its span, when it has both ends.
    pub fn range(&self) -> Option<ValueRange> {
        match self {
            FitTarget::Domain(domain) => domain.range(),
            FitTarget::FractionRange(range) => Some(*range),
        }
    }

    /// `fit` into it, for a value of `value_type` ([`ResolvedFit::new`]); `None` as is. An
    /// internal error on a fit as is into a domain, which [`Fit::fits_into`] rules out.
    pub fn resolved(&self, fit: Fit, value_type: ValueType) -> Result<Option<ResolvedFit>> {
        let domain = match self {
            FitTarget::Domain(domain) => *domain,
            FitTarget::FractionRange(_) if fit == Fit::AsIs => return Ok(None),
            FitTarget::FractionRange(range) => range.as_domain()?,
        };
        ResolvedFit::new(fit, &domain, value_type).map(Some)
    }
}

impl ResolvedFit {
    /// `fit` into `domain`, for a value of `value_type`: an excluded bound
    /// clamps one `f32` step inside it, the coarsest precision reading it, and
    /// an integer to the whole values inside, among which it wraps. Errs on a
    /// domain holding none of them, and as an internal error on a fit as is, which leaves a value
    /// out of any domain, and on a wrap or a remap into a domain open at one end, which
    /// [`Fit::fits_into`] rules out.
    pub fn new(fit: Fit, domain: &Domain, value_type: ValueType) -> Result<Self> {
        let is_integer = value_type.is_integer();
        let (mut min, mut max) = (
            match domain.min() {
                Bound::Unbounded => f64::NEG_INFINITY,
                Bound::Inclusive(FloatBits(min)) => min,
                Bound::Exclusive(FloatBits(min)) => f64::from((min as f32).next_up()),
            },
            match domain.max() {
                Bound::Unbounded => f64::INFINITY,
                Bound::Inclusive(FloatBits(max)) => max,
                Bound::Exclusive(FloatBits(max)) => f64::from((max as f32).next_down()),
            },
        );
        if is_integer {
            (min, max) = (min.ceil(), max.floor());
        }
        if min > max {
            return Err(user_error!("no {value_type:?} value is in {domain:?}")
                .fix("widen the input's range in its scene"));
        }
        let unbounded = || internal_error!("a {fit:?} fit into {domain:?}, open at one end");
        Ok(match fit {
            Fit::AsIs => {
                return Err(internal_error!(
                    "a fit as is resolved into {domain:?}, which it leaves the value out of"
                ));
            }
            Fit::Clamp => ResolvedFit::Clamp {
                min: FloatBits(min),
                max: FloatBits(max),
            },
            Fit::Wrap => {
                let range = domain.range().ok_or_else(unbounded)?;
                let period = if is_integer {
                    max - min + 1.
                } else {
                    range.max.0 - range.min.0
                };
                if period > 0. {
                    ResolvedFit::Wrap {
                        start: FloatBits(min),
                        period: FloatBits(period),
                    }
                } else {
                    ResolvedFit::Clamp {
                        min: FloatBits(min),
                        max: FloatBits(max),
                    }
                }
            }
            Fit::Remap(range) => {
                if !domain.is_bounded() {
                    return Err(unbounded());
                }
                ResolvedFit::Remap(range.onto(ValueRange::new(min, max)))
            }
        })
    }

    /// `value` fitted.
    pub fn fitted(self, value: f64) -> f64 {
        match self {
            ResolvedFit::Clamp { min, max } => value.max(min.0).min(max.0),
            ResolvedFit::Wrap { start, period } => start.0 + (value - start.0).rem_euclid(period.0),
            ResolvedFit::Remap(affine) => affine.applied(value),
        }
    }
}

impl ValueRange {
    pub fn new(min: f64, max: f64) -> Self {
        Self {
            min: FloatBits(min),
            max: FloatBits(max),
        }
    }

    /// Its values, both ends included. Errs on a range of a NaN end, or whose ends are out of
    /// order.
    pub fn as_domain(&self) -> Result<Domain> {
        Domain::inclusive(self.min.0, self.max.0)
    }

    /// [0, 1] mapped onto it.
    pub fn from_unit(&self) -> Affine {
        Affine::new(self.max.0 - self.min.0, self.min.0)
    }

    /// Each value of it at the same place in `onto`: `onto`'s start when it is a single point.
    pub fn onto(&self, onto: ValueRange) -> Affine {
        let (min, max) = (onto.min.0, onto.max.0);
        let span = self.max.0 - self.min.0;
        if span == 0. {
            return Affine::new(0., min);
        }
        let scale = (max - min) / span;
        Affine::new(scale, min - self.min.0 * scale)
    }
}

impl Affine {
    pub fn new(scale: f64, offset: f64) -> Self {
        Self {
            scale: FloatBits(scale),
            offset: FloatBits(offset),
        }
    }

    pub fn applied(self, value: f64) -> f64 {
        value * self.scale.0 + self.offset.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved_fit(fit: Fit, domain: Domain, value_type: ValueType) -> ResolvedFit {
        ResolvedFit::new(fit, &domain, value_type).unwrap()
    }

    fn number_fit(fit: Fit, min: f64, max: f64) -> ResolvedFit {
        resolved_fit(fit, Domain::inclusive(min, max).unwrap(), ValueType::Number)
    }

    #[test]
    fn a_remap_maps_its_bounds_onto_the_domain() {
        let remap = number_fit(Fit::Remap(ValueRange::new(-1., 1.)), 2., 6.);
        assert_eq!(remap.fitted(-1.), 2.);
        assert_eq!(remap.fitted(0.), 4.);
        assert_eq!(remap.fitted(1.), 6.);
    }

    /// A negative value wraps from the top, as a phase does, not
    /// mirrored around 0 as `%` would.
    #[test]
    fn a_negative_value_wraps_from_the_top() {
        let wrap = number_fit(Fit::Wrap, 0., 1.);
        assert!((wrap.fitted(-0.25) - 0.75).abs() < 1e-12);
        assert!((wrap.fitted(1.25) - 0.25).abs() < 1e-12);
        let whole = resolved_fit(
            Fit::Wrap,
            Domain::inclusive(0., 9.).unwrap(),
            ValueType::Integer,
        );
        assert_eq!(whole.fitted(-1.), 9., "an integer wraps among 0..=9");
        assert_eq!(whole.fitted(10.), 0.);
    }

    #[test]
    fn a_clamp_stays_inside_an_excluded_bound() {
        let below_one = Domain::new(Bound::inclusive(0.), Bound::exclusive(1.)).unwrap();
        let clamped = resolved_fit(Fit::Clamp, below_one, ValueType::Number).fitted(3.);
        assert!(clamped < 1. && clamped > 0.99);
        assert!((clamped as f32) < 1., "still inside once an f32");
        let remapped = resolved_fit(
            Fit::Remap(ValueRange::new(0., 2.)),
            below_one,
            ValueType::Number,
        );
        assert!(remapped.fitted(2.) < 1., "a remap lands inside too");
    }

    /// An integer is clamped to the whole values inside the domain, never
    /// rounded out of it afterwards.
    #[test]
    fn an_integer_clamps_to_the_whole_values_inside() {
        let half = Domain::inclusive(0., 0.5).unwrap();
        assert_eq!(
            resolved_fit(Fit::Clamp, half, ValueType::Integer).fitted(3.),
            0.
        );
        let none = Domain::inclusive(0.2, 0.8).unwrap();
        assert!(ResolvedFit::new(Fit::Clamp, &none, ValueType::Integer).is_err());
    }

    #[test]
    fn a_wrap_into_a_domain_open_at_one_end_is_refused() {
        assert!(ResolvedFit::new(Fit::Wrap, &Domain::NON_NEGATIVE, ValueType::Number).is_err());
    }
}
