use crate::val_enum::EnumOption;
use crate::{Bound, Domain, TypeKind, ValueRange};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, user_error};

/// How a UI edits the values of an input: presentation only
/// (`270-Editing Specs and Authored Defaults.md`). What the
/// compiled code receives is the slot's type and domain, where it starts its
/// default (`InputSlot::default`), so editing a spec never changes what
/// renders. The Player reads none.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(try_from = "EditingSpecFields", into = "EditingSpecFields")]
pub struct EditingSpec {
    pub soft_range: SoftRange,
    pub scale: Scale,
    pub step: Option<Step>,
    /// The decimals a widget shows; it never rounds a value.
    pub precision: Option<u8>,
    pub hint: EditingHint,
}

/// The span a control covers, inside the slot's domain, applied to each
/// component of a vector: a value typed outside it is still taken. An end
/// left `None` is infinite, the domain's end standing in for it
/// ([`EditingSpec::display_range`]).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct SoftRange {
    pub min: Option<FloatBits<f64>>,
    pub max: Option<FloatBits<f64>>,
}

/// How a control moves along the values, and how fast a drag goes, each
/// scale in its own unit so a speed meant for the other can't be written.
/// A missing speed is decided by [`EditingSpec::drag_speed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scale {
    /// `drag_speed`: a difference in the value's unit per CSS cm (96 / 2.54
    /// points).
    Linear { drag_speed: Option<FloatBits<f64>> },
    /// The magnitude moves by powers of ten: `drag_log_speed` in decades per
    /// CSS cm, the value multiplied by 10 to that power per cm.
    Logarithmic {
        drag_log_speed: Option<FloatBits<f64>>,
    },
}

/// A drag's speed, resolved: what [`EditingSpec::drag_speed`] answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragSpeed {
    Linear { per_cm: f64 },
    Logarithmic { decades_per_cm: f64 },
}

/// The grid `origin + k * size` a drag snaps to (`size: 2, origin: 1` for an
/// odd kernel size). A typed value is taken as typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Step {
    pub size: FloatBits<f64>,
    pub origin: FloatBits<f64>,
}

/// What a type's widget needs beyond a range and a step.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum EditingHint {
    #[default]
    None,
    /// An Enum's dropdown entries, in order: each option's label, and the
    /// integer a shader receives for it. The slot's contract lists their ids
    /// (`SimpleInput::options`).
    Options(Vec<EnumOption>),
}

/// How many CSS cm a drag takes to cross a range it covers, when the input
/// declares no speed.
const CM_TO_CROSS_A_RANGE: f64 = 5.0;

impl EditingSpec {
    /// A dropdown of `options`.
    pub fn of_options(options: Vec<EnumOption>) -> Self {
        Self {
            hint: EditingHint::Options(options),
            ..Self::default()
        }
    }

    /// A control spanning `min..=max`, a value typed outside it still taken.
    pub fn of_soft_range(min: f64, max: f64) -> Self {
        Self {
            soft_range: SoftRange::new(Some(min), Some(max)),
            ..Self::default()
        }
    }

    /// An Enum's dropdown entries; none for any other spec.
    pub fn options(&self) -> &[EnumOption] {
        match &self.hint {
            EditingHint::Options(options) => options,
            EditingHint::None => &[],
        }
    }

    /// `value` on its step, the nearest point of the grid: what a drag and a
    /// fader both set. `value` itself with no step.
    pub fn snapped(&self, value: f64) -> f64 {
        match self.step {
            Some(step) => step.snapped(value),
            None => value,
        }
    }

    /// The span a control shows: each end the soft range's, else the
    /// domain's (`domain`, the slot's, `None` for a kind with none), else
    /// infinite. Each widget decides what it needs of it (a fill, both ends).
    pub fn display_range(&self, domain: Option<&Domain>) -> SoftRange {
        let end = |soft: Option<FloatBits<f64>>, bound: Option<Bound>| {
            soft.or_else(|| bound.and_then(Bound::value).map(FloatBits))
        };
        SoftRange {
            min: end(self.soft_range.min, domain.map(Domain::min)),
            max: end(self.soft_range.max, domain.map(Domain::max)),
        }
    }

    /// How fast a drag goes: the declared speed, else the display range
    /// crossed in 5 cm when it has both ends (on a logarithmic scale, both of
    /// one sign and non-zero), else one suiting a value of `kind`. Never from
    /// the step: a step snaps to whole multiples or caps the precision, and
    /// neither says how fast a drag should go.
    pub fn drag_speed(&self, domain: Option<&Domain>, kind: TypeKind) -> DragSpeed {
        let range = self.display_range(domain).finite();
        match self.scale {
            Scale::Linear { drag_speed } => DragSpeed::Linear {
                per_cm: drag_speed.map(|speed| speed.0).unwrap_or_else(|| {
                    match range.filter(|range| range.max.0 > range.min.0) {
                        Some(range) => (range.max.0 - range.min.0) / CM_TO_CROSS_A_RANGE,
                        None => match kind {
                            TypeKind::Integer
                            | TypeKind::IntVector2
                            | TypeKind::IntVector3
                            | TypeKind::IntVector4 => 1.0,
                            _ => 0.1,
                        },
                    }
                }),
            },
            Scale::Logarithmic { drag_log_speed } => DragSpeed::Logarithmic {
                decades_per_cm: drag_log_speed.map(|speed| speed.0).unwrap_or_else(|| {
                    let decades = range
                        .filter(|range| range.min.0 * range.max.0 > 0.0)
                        .map(|range| (range.max.0.abs().log10() - range.min.0.abs().log10()).abs())
                        .filter(|decades| *decades > 0.0);
                    match decades {
                        Some(decades) => decades / CM_TO_CROSS_A_RANGE,
                        None => 0.2,
                    }
                }),
            },
        }
    }
}

impl SoftRange {
    /// Errors on a `NaN` or infinite end (an infinite end is `None`), or a
    /// `min` above `max`.
    pub fn verified(min: Option<f64>, max: Option<f64>) -> Result<Self> {
        if [min, max]
            .into_iter()
            .flatten()
            .any(|end| !end.is_finite())
        {
            return Err(
                user_error!("a soft range's end is not a finite number")
                    .fix("leave an infinite end out, as null"),
            );
        }
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(user_error!("a soft range from {min} to {max} is empty").fix("swap its ends"));
        }
        Ok(Self::new(min, max))
    }

    fn new(min: Option<f64>, max: Option<f64>) -> Self {
        Self {
            min: min.map(FloatBits),
            max: max.map(FloatBits),
        }
    }

    /// Its two ends, when it has both.
    pub fn finite(&self) -> Option<ValueRange> {
        Some(ValueRange::new(self.min?.0, self.max?.0))
    }

    fn is_infinite(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }
}

impl Default for Scale {
    fn default() -> Self {
        Scale::Linear { drag_speed: None }
    }
}

impl Step {
    pub fn snapped(self, value: f64) -> f64 {
        self.origin.0 + ((value - self.origin.0) / self.size.0).round() * self.size.0
    }
}

impl EditingHint {
    fn is_none(&self) -> bool {
        matches!(self, EditingHint::None)
    }
}

/// The serialized form: flat, each scale's speed a key of its own, verified
/// when read.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditingSpecFields {
    /// `{"min": 0, "max": null}`: an end `null` is infinite.
    #[serde(default, skip_serializing_if = "SoftRange::is_infinite")]
    soft_range: SoftRange,
    /// `"linear"` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scale: Option<ScaleName>,
    /// A difference in the value's unit per CSS cm; only on a linear scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drag_speed: Option<FloatBits<f64>>,
    /// Decades per CSS cm; only on a logarithmic scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drag_log_speed: Option<FloatBits<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<FloatBits<f64>>,
    /// Where the step's grid starts, 0 when absent; only with a `step`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step_origin: Option<FloatBits<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    precision: Option<u8>,
    #[serde(default, skip_serializing_if = "EditingHint::is_none")]
    hint: EditingHint,
}

#[derive(Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ScaleName {
    Linear,
    Log,
}

impl TryFrom<EditingSpecFields> for EditingSpec {
    type Error = utils::Error;
    fn try_from(fields: EditingSpecFields) -> Result<Self> {
        let soft_range = SoftRange::verified(
            fields.soft_range.min.map(|end| end.0),
            fields.soft_range.max.map(|end| end.0),
        )?;
        let speed = |speed: Option<FloatBits<f64>>, key: &str| -> Result<Option<FloatBits<f64>>> {
            match speed {
                Some(FloatBits(speed)) if !(speed.is_finite() && speed > 0.0) => {
                    Err(user_error!("a {key} of {speed} is not a positive number"))
                }
                speed => Ok(speed),
            }
        };
        let scale = match (fields.scale.unwrap_or(ScaleName::Linear), fields.drag_speed, fields.drag_log_speed)
        {
            (ScaleName::Linear, drag_speed, None) => Scale::Linear {
                drag_speed: speed(drag_speed, "drag_speed")?,
            },
            (ScaleName::Log, None, drag_log_speed) => Scale::Logarithmic {
                drag_log_speed: speed(drag_log_speed, "drag_log_speed")?,
            },
            (ScaleName::Linear, _, Some(_)) => {
                return Err(user_error!("a drag_log_speed on a linear scale")
                    .fix("write a drag_speed, or set the scale to \"log\""));
            }
            (ScaleName::Log, Some(_), _) => {
                return Err(user_error!("a drag_speed on a logarithmic scale")
                    .fix("write a drag_log_speed, in decades per cm"));
            }
        };
        let step = match (fields.step, fields.step_origin) {
            (Some(FloatBits(size)), _) if !(size.is_finite() && size > 0.0) => {
                return Err(user_error!("a step of {size} is not a positive number"));
            }
            (_, Some(FloatBits(origin))) if !origin.is_finite() => {
                return Err(user_error!("a step_origin of {origin} is not a finite number"));
            }
            (Some(size), origin) => Some(Step {
                size,
                origin: origin.unwrap_or(FloatBits(0.0)),
            }),
            (None, Some(_)) => {
                return Err(user_error!("a step_origin with no step").fix("add the step it starts"));
            }
            (None, None) => None,
        };
        Ok(EditingSpec {
            soft_range,
            scale,
            step,
            precision: fields.precision,
            hint: fields.hint,
        })
    }
}

impl From<EditingSpec> for EditingSpecFields {
    fn from(spec: EditingSpec) -> Self {
        let (scale, drag_speed, drag_log_speed) = match spec.scale {
            Scale::Linear { drag_speed } => (None, drag_speed, None),
            Scale::Logarithmic { drag_log_speed } => (Some(ScaleName::Log), None, drag_log_speed),
        };
        Self {
            soft_range: spec.soft_range,
            scale,
            drag_speed,
            drag_log_speed,
            step: spec.step.map(|step| step.size),
            step_origin: spec
                .step
                .map(|step| step.origin)
                .filter(|origin| origin.0 != 0.0),
            precision: spec.precision,
            hint: spec.hint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(json: &str) -> Result<EditingSpec> {
        serde_json::from_str(json).map_err(|error| user_error!("{error}"))
    }

    #[test]
    fn an_infinite_soft_range_end_falls_back_to_the_domain_s() {
        let at_least_zero = spec(r#"{"soft_range": {"min": 0, "max": null}}"#).unwrap();
        let unit = Domain::inclusive(-1.0, 1.0).unwrap();
        let shown = at_least_zero.display_range(Some(&unit));
        assert_eq!(shown.finite(), Some(ValueRange::new(0.0, 1.0)));
        let unbounded = at_least_zero.display_range(Some(&Domain::UNBOUNDED));
        assert_eq!((unbounded.min, unbounded.max), (Some(FloatBits(0.0)), None));
    }

    #[test]
    fn a_missing_speed_crosses_the_display_range_or_suits_the_kind() {
        let declared = spec(r#"{"drag_speed": 3}"#).unwrap();
        assert_eq!(
            declared.drag_speed(None, TypeKind::Number),
            DragSpeed::Linear { per_cm: 3.0 }
        );
        let ranged = EditingSpec::of_soft_range(0.0, 10.0);
        assert_eq!(
            ranged.drag_speed(None, TypeKind::Number),
            DragSpeed::Linear { per_cm: 2.0 }
        );
        let open = EditingSpec::default();
        assert_eq!(
            open.drag_speed(Some(&Domain::UNBOUNDED), TypeKind::Integer),
            DragSpeed::Linear { per_cm: 1.0 }
        );
        let log = spec(r#"{"scale": "log", "soft_range": {"min": 0.01, "max": 100}}"#).unwrap();
        let DragSpeed::Logarithmic { decades_per_cm } = log.drag_speed(None, TypeKind::Number) else {
            panic!("a logarithmic scale drags in decades");
        };
        assert!((decades_per_cm - 4.0 / 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_step_snaps_to_its_grid_from_its_origin() {
        let odd = spec(r#"{"step": 2, "step_origin": 1}"#).unwrap();
        assert_eq!(odd.snapped(4.2), 5.0);
        assert_eq!(odd.snapped(2.9), 3.0);
        assert_eq!(spec(r#"{"step": 0.5}"#).unwrap().snapped(1.3), 1.5);
    }

    #[test]
    fn a_spec_refuses_what_it_could_not_mean() {
        assert!(spec(r#"{"drag_log_speed": 1}"#).is_err(), "a log speed on a linear scale");
        assert!(spec(r#"{"scale": "log", "drag_speed": 1}"#).is_err());
        assert!(spec(r#"{"soft_range": {"min": 2, "max": 1}}"#).is_err());
        assert!(spec(r#"{"step_origin": 1}"#).is_err(), "an origin with no step");
        assert!(spec(r#"{"drag_speed": -1}"#).is_err());
        assert!(spec(r#"{"step": 0}"#).is_err());
    }

    #[test]
    fn a_spec_reads_back_as_written() {
        let written = spec(
            r#"{"soft_range": {"min": 0.1, "max": null}, "scale": "log", "drag_log_speed": 0.5,
                "step": 2, "step_origin": 1, "precision": 3}"#,
        )
        .unwrap();
        let json = serde_json::to_string(&written).unwrap();
        assert_eq!(spec(&json).unwrap(), written);
    }
}
