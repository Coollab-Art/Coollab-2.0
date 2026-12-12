use crate::val_enum::EnumOption;
use crate::{Bound, Domain, ValueRange, ValueType};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, user_error};

/// How a UI edits the values of an input: presentation only
/// (`270-Editing Specs and Authored Defaults.md`, `298-Editing Specs and Periodic Domains.md`). What the
/// compiled code receives is the slot's type and domain, where it starts its
/// default (`InputSlot::default`), so editing a spec never changes what
/// renders. The Player reads none. A time's numbers - its soft range, step and drag speed - are
/// in seconds, as its widget edits it, not in the nanoseconds it holds.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(try_from = "EditingSpecFields", into = "EditingSpecFields")]
pub struct EditingSpec {
    pub soft_range: SoftRange,
    pub scale: Scale,
    pub step: Option<Step>,
    /// The decimals a widget shows, at most [`Self::MAX_PRECISION`]; it
    /// never rounds a value.
    pub precision: Option<u8>,
    pub hint: EditingHint,
}

/// The span a control covers, inside the slot's domain, applied to each
/// component of a vector: a value typed outside it is still taken. An end
/// left `None` is infinite, the domain's end standing in for it
/// ([`EditingSpec::display_range`]).
/// Its ends are finite and in order, whatever builds it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct SoftRange {
    min: Option<FloatBits<f64>>,
    max: Option<FloatBits<f64>>,
}

/// How a control moves along the values, and how fast a drag goes, each
/// scale in its own unit so a speed meant for the other can't be written.
/// A missing speed is decided by [`EditingSpec::drag_speed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scale {
    /// `drag_speed`: a difference in the value's unit per CSS cm
    /// ([`POINTS_PER_CM`]).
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
/// odd kernel size). A typed value is taken as typed. Its size is positive
/// and finite, its origin finite, whatever builds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(try_from = "StepFields", into = "StepFields")]
pub struct Step {
    size: FloatBits<f64>,
    origin: FloatBits<f64>,
}

/// The serialized form of a [`Step`], verified when read.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
struct StepFields {
    size: f64,
    origin: f64,
}

impl TryFrom<StepFields> for Step {
    type Error = utils::Error;

    fn try_from(fields: StepFields) -> Result<Self> {
        Step::new(fields.size, fields.origin)
    }
}

impl From<Step> for StepFields {
    fn from(step: Step) -> Self {
        Self {
            size: step.size(),
            origin: step.origin(),
        }
    }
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
    /// (`LeafInput::options`).
    Options(Vec<EnumOption>),
}

/// How many CSS cm a drag takes to cross a range it covers, when the input
/// declares no speed.
const CM_TO_CROSS_A_RANGE: f64 = 20.0;

/// A CSS cm, in points: what a drag speed per cm is measured against.
pub const POINTS_PER_CM: f64 = 96.0 / 2.54;

impl EditingSpec {
    /// The most decimals a widget shows.
    pub const MAX_PRECISION: u8 = 12;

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

    /// Errors on what a widget of a `value_type` cannot do: a precision on a time, whose text
    /// shows its units (`13m 41s`), with no decimals to set.
    pub fn verify_for(&self, value_type: ValueType) -> Result<()> {
        if self.precision.is_some()
            && matches!(value_type, ValueType::Duration | ValueType::TimePoint)
        {
            return Err(user_error!("a {value_type:?} declares a precision")
                .fix("remove `precision`: a time is shown in its units, with no decimals to set"));
        }
        Ok(())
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

    /// The span a control of a `value_type` shows: each end the soft range's, else its
    /// ValueType's ([`SoftRange::of_value_type`]), else the domain's (`domain`, the slot's,
    /// `None` for a ValueType with none), else infinite; a soft end past the domain's is held
    /// at it. Each widget decides what it needs of it (a fill, both ends).
    pub fn display_range(&self, domain: Option<&Domain>, value_type: ValueType) -> SoftRange {
        let of_value_type = SoftRange::of_value_type(value_type);
        let soft_range = SoftRange::new(
            self.soft_range.min().or(of_value_type.min()),
            self.soft_range.max().or(of_value_type.max()),
        );
        soft_range.within(domain)
    }

    /// How fast a drag goes: the declared speed, else the display range
    /// crossed in `CM_TO_CROSS_A_RANGE` cm when it has both ends (on a
    /// logarithmic scale, both of one sign and non-zero), else one suiting a
    /// value of `value_type`. Never from the step.
    // A step snaps to whole multiples or caps the precision: neither says how
    // fast a drag should go.
    pub fn drag_speed(&self, domain: Option<&Domain>, value_type: ValueType) -> DragSpeed {
        let range = self.display_range(domain, value_type).both_ends();
        match self.scale {
            Scale::Linear { drag_speed } => DragSpeed::Linear {
                per_cm: drag_speed.map(|speed| speed.0).unwrap_or_else(|| {
                    match range.filter(|range| range.max.0 > range.min.0) {
                        Some(range) => (range.max.0 - range.min.0) / CM_TO_CROSS_A_RANGE,
                        None if value_type.is_integer() => 0.25,
                        // A hundredth of a second per point, as Coollab 1 dragged a time.
                        None if matches!(
                            value_type,
                            ValueType::Duration | ValueType::TimePoint
                        ) =>
                        {
                            0.01 * POINTS_PER_CM
                        }
                        None => 0.025,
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
                        None => DragSpeed::DEFAULT_LOGARITHMIC.per_cm(),
                    }
                }),
            },
        }
    }
}

impl DragSpeed {
    /// What a logarithmic drag goes at with nothing to decide it from.
    pub const DEFAULT_LOGARITHMIC: DragSpeed = DragSpeed::Logarithmic {
        decades_per_cm: 0.05,
    };

    /// The speed of a drag over `range`, a range belonging to no input: as an
    /// input spanning it would drag ([`EditingSpec::drag_speed`]).
    pub fn across(range: ValueRange) -> Self {
        EditingSpec::of_soft_range(range.min.0, range.max.0).drag_speed(None, ValueType::Number)
    }

    /// Its number, per CSS cm, in its scale's unit: the value's, or decades.
    pub fn per_cm(self) -> f64 {
        match self {
            DragSpeed::Linear { per_cm } => per_cm,
            DragSpeed::Logarithmic { decades_per_cm } => decades_per_cm,
        }
    }
}

impl SoftRange {
    /// The span a control of `value_type` starts with when its input declares none: a
    /// `Length` from 0, though a negative one is taken (a disk of negative radius, made to
    /// glow), and a percentage of a range or an opacity its range ([`ValueType::fraction_range`]),
    /// though 120% is taken too; none for any other ValueType, whose domain bounds it.
    pub fn of_value_type(value_type: ValueType) -> SoftRange {
        match value_type.fraction_range() {
            Some(range) => SoftRange::new(Some(range.min.0), Some(range.max.0)),
            None if value_type == ValueType::Length => SoftRange::new(Some(0.0), None),
            None => SoftRange::default(),
        }
    }

    /// Errors on a `NaN` or infinite end (an infinite end is `None`), or a
    /// `min` above `max`.
    pub fn verified(min: Option<f64>, max: Option<f64>) -> Result<Self> {
        if [min, max].into_iter().flatten().any(|end| !end.is_finite()) {
            return Err(user_error!("a soft range's end is not a finite number")
                .fix("leave an infinite end out, as null"));
        }
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(
                user_error!("a soft range from {min} to {max} is empty").fix("swap its ends")
            );
        }
        Ok(Self::new(min, max))
    }

    /// Ends already verified.
    fn new(min: Option<f64>, max: Option<f64>) -> Self {
        Self {
            min: min.map(FloatBits),
            max: max.map(FloatBits),
        }
    }

    /// Each end held inside `domain`, else the domain's, else infinite.
    pub fn within(&self, domain: Option<&Domain>) -> SoftRange {
        let bound = |bound: fn(&Domain) -> Bound| domain.map(bound).and_then(Bound::value);
        let (domain_min, domain_max) = (bound(Domain::min), bound(Domain::max));
        let inside = |end: f64| {
            let end = domain_min.map_or(end, |min| end.max(min));
            domain_max.map_or(end, |max| end.min(max))
        };
        SoftRange::new(
            self.min().map(inside).or(domain_min),
            self.max().map(inside).or(domain_max),
        )
    }

    pub fn min(&self) -> Option<f64> {
        self.min.map(|end| end.0)
    }

    pub fn max(&self) -> Option<f64> {
        self.max.map(|end| end.0)
    }

    /// Its low end set to `min`, infinite when `None`; a finite `min` above
    /// its high end takes the high end along, a non-finite one is ignored.
    pub fn set_min(&mut self, min: Option<f64>) {
        if min.is_some_and(|min| !min.is_finite()) {
            return;
        }
        self.min = min.map(FloatBits);
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min.0 > max.0
        {
            self.max = Some(min);
        }
    }

    /// Its high end set to `max`, as [`Self::set_min`] sets the low one.
    pub fn set_max(&mut self, max: Option<f64>) {
        if max.is_some_and(|max| !max.is_finite()) {
            return;
        }
        self.max = max.map(FloatBits);
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min.0 > max.0
        {
            self.min = Some(max);
        }
    }

    /// Its two ends, when it has both.
    pub fn both_ends(&self) -> Option<ValueRange> {
        Some(ValueRange::new(self.min()?, self.max()?))
    }

    fn has_no_end(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }
}

impl Default for Scale {
    fn default() -> Self {
        Scale::Linear { drag_speed: None }
    }
}

impl Step {
    /// Errors on a size that is not a positive number, or an origin that is
    /// not a finite one.
    pub fn new(size: f64, origin: f64) -> Result<Self> {
        if !(size.is_finite() && size > 0.0) {
            return Err(user_error!("a step of {size} is not a positive number")
                .fix("give a positive step, or none"));
        }
        if !origin.is_finite() {
            return Err(
                user_error!("a step_origin of {origin} is not a finite number")
                    .fix("give a finite origin, or leave it out for 0"),
            );
        }
        Ok(Self {
            size: FloatBits(size),
            origin: FloatBits(origin),
        })
    }

    pub fn size(self) -> f64 {
        self.size.0
    }

    pub fn origin(self) -> f64 {
        self.origin.0
    }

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
    #[serde(default, skip_serializing_if = "SoftRange::has_no_end")]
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
        let soft_range = SoftRange::verified(fields.soft_range.min(), fields.soft_range.max())?;
        let speed = |speed: Option<FloatBits<f64>>, key: &str| -> Result<Option<FloatBits<f64>>> {
            match speed {
                Some(FloatBits(speed)) if !(speed.is_finite() && speed > 0.0) => Err(user_error!(
                    "a {key} of {speed} is not a positive number"
                )
                .fix("give a positive speed, or leave it out for one decided from the range")),
                speed => Ok(speed),
            }
        };
        let scale = match (
            fields.scale.unwrap_or(ScaleName::Linear),
            fields.drag_speed,
            fields.drag_log_speed,
        ) {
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
            (Some(FloatBits(size)), origin) => {
                Some(Step::new(size, origin.map_or(0.0, |origin| origin.0))?)
            }
            (None, Some(_)) => {
                return Err(user_error!("a step_origin with no step").fix("add the step it starts"));
            }
            (None, None) => None,
        };
        if let Some(precision) = fields.precision.filter(|&p| p > EditingSpec::MAX_PRECISION) {
            return Err(
                user_error!("a precision of {precision} decimals").fix(format!(
                    "show at most {} decimals",
                    EditingSpec::MAX_PRECISION
                )),
            );
        }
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
        Ok(serde_json::from_str(json)?)
    }

    /// A command taking a step documents the fields it is written with, not its bits.
    #[test]
    fn a_step_s_schema_is_its_serialized_form() {
        let schema = serde_json::to_string(&schemars::schema_for!(Step)).unwrap();
        assert!(
            schema.contains("\"size\"") && schema.contains("\"origin\""),
            "{schema}"
        );
    }

    /// A mapping saves its step on its own, outside a spec.
    #[test]
    fn a_saved_step_is_verified_when_read() {
        let step = Step::new(2.0, 1.0).unwrap();
        let saved = serde_json::to_string(&step).unwrap();
        assert_eq!(serde_json::from_str::<Step>(&saved).unwrap(), step);
        assert!(serde_json::from_str::<Step>(r#"{"size": 0, "origin": 0}"#).is_err());
    }

    /// A time's text shows its units, with no decimals for a precision to set.
    #[test]
    fn a_precision_is_refused_on_a_time() {
        let two_decimals = spec(r#"{"precision": 2}"#).unwrap();
        two_decimals.verify_for(ValueType::Number).unwrap();
        assert!(two_decimals.verify_for(ValueType::Duration).is_err());
        assert!(two_decimals.verify_for(ValueType::TimePoint).is_err());
        EditingSpec::default()
            .verify_for(ValueType::Duration)
            .unwrap();
    }

    #[test]
    fn an_infinite_soft_range_end_falls_back_to_the_domain_s() {
        let at_least_zero = spec(r#"{"soft_range": {"min": 0, "max": null}}"#).unwrap();
        let unit = Domain::inclusive(-1.0, 1.0).unwrap();
        let shown = at_least_zero.display_range(Some(&unit), ValueType::Number);
        assert_eq!(shown.both_ends(), Some(ValueRange::new(0.0, 1.0)));
        let unbounded = at_least_zero.display_range(Some(&Domain::UNBOUNDED), ValueType::Number);
        assert_eq!((unbounded.min(), unbounded.max()), (Some(0.0), None));
    }

    #[test]
    fn a_soft_end_past_the_domain_is_shown_at_the_domain_s() {
        let wide = EditingSpec::of_soft_range(-5.0, 2.0);
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        assert_eq!(
            wide.display_range(Some(&unit), ValueType::Number)
                .both_ends(),
            Some(ValueRange::new(0.0, 1.0))
        );
    }

    /// A length's control starts at 0, its domain still taking a negative one; a declared end
    /// wins over the ValueType's.
    #[test]
    fn a_length_is_shown_from_zero_but_not_bounded_there() {
        let domain = Domain::of_value_type(&ValueType::Length);
        assert_eq!(domain, Some(Domain::UNBOUNDED));
        let shown = EditingSpec::default().display_range(domain.as_ref(), ValueType::Length);
        assert_eq!((shown.min(), shown.max()), (Some(0.0), None));
        let declared = EditingSpec::of_soft_range(-1.0, 1.0);
        let shown = declared.display_range(domain.as_ref(), ValueType::Length);
        assert_eq!(shown.both_ends(), Some(ValueRange::new(-1.0, 1.0)));
    }

    #[test]
    fn setting_one_end_past_the_other_takes_the_other_along() {
        let mut range = SoftRange::verified(Some(0.0), Some(1.0)).unwrap();
        range.set_min(Some(3.0));
        assert_eq!((range.min(), range.max()), (Some(3.0), Some(3.0)));
        range.set_max(Some(-1.0));
        assert_eq!((range.min(), range.max()), (Some(-1.0), Some(-1.0)));
        range.set_max(Some(f64::INFINITY));
        assert_eq!(range.max(), Some(-1.0), "a non-finite end is ignored");
        range.set_min(None);
        assert_eq!(range.min(), None);
    }

    #[test]
    fn a_missing_speed_crosses_the_display_range_or_suits_the_kind() {
        let declared = spec(r#"{"drag_speed": 3}"#).unwrap();
        assert_eq!(
            declared.drag_speed(None, ValueType::Number),
            DragSpeed::Linear { per_cm: 3.0 }
        );
        let ranged = EditingSpec::of_soft_range(0.0, 10.0);
        assert_eq!(
            ranged.drag_speed(None, ValueType::Number),
            DragSpeed::Linear { per_cm: 0.5 }
        );
        let open = EditingSpec::default();
        assert_eq!(
            open.drag_speed(Some(&Domain::UNBOUNDED), ValueType::Integer),
            DragSpeed::Linear { per_cm: 0.25 }
        );
        let log = spec(r#"{"scale": "log", "soft_range": {"min": 0.01, "max": 100}}"#).unwrap();
        let DragSpeed::Logarithmic { decades_per_cm } = log.drag_speed(None, ValueType::Number)
        else {
            panic!("a logarithmic scale drags in decades");
        };
        assert!((decades_per_cm - 4.0 / 20.0).abs() < 1e-12);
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
        assert!(
            spec(r#"{"drag_log_speed": 1}"#).is_err(),
            "a log speed on a linear scale"
        );
        assert!(spec(r#"{"scale": "log", "drag_speed": 1}"#).is_err());
        assert!(spec(r#"{"soft_range": {"min": 2, "max": 1}}"#).is_err());
        assert!(
            spec(r#"{"step_origin": 1}"#).is_err(),
            "an origin with no step"
        );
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
