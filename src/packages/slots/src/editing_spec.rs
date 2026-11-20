use crate::val_enum::EnumOption;
use crate::{TypeKind, ValueRange};
use serde::{Deserialize, Serialize};
use utils::FloatBits;

/// How a UI edits the values of an input: presentation only
/// (`270-Editing Specs and Authored Defaults.md`). What the
/// compiled code receives is the slot's type and domain, where it starts its
/// default (`InputSlot::default`), so editing a spec never changes what
/// renders. The Player reads none.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct EditingSpec {
    /// The span a slider covers, inside the slot's domain, applied to each
    /// component of a vector: a value typed outside it is still taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_range: Option<ValueRange>,
    /// The increment a drag moves by (an odd kernel size steps by 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<FloatBits<f64>>,
    #[serde(default, skip_serializing_if = "EditingHint::is_none")]
    pub hint: EditingHint,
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

impl EditingSpec {
    /// A dropdown of `options`.
    pub fn of_options(options: Vec<EnumOption>) -> Self {
        Self {
            hint: EditingHint::Options(options),
            ..Self::default()
        }
    }

    /// A slider spanning `min..=max`, a value typed outside it still taken.
    pub fn of_soft_range(min: f64, max: f64) -> Self {
        Self {
            soft_range: Some(ValueRange::new(min, max)),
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

    pub fn step_f64(&self) -> Option<f64> {
        self.step.map(|step| step.0)
    }

    /// `value` on its step, the nearest multiple: what a drag and a fader
    /// both set. `value` itself with no step.
    pub fn snapped(&self, value: f64) -> f64 {
        match self.step_f64().filter(|step| *step > 0.0) {
            Some(step) => (value / step).round() * step,
            None => value,
        }
    }

    /// The span a slider or a fader covers: its soft range, or else one
    /// suiting a value of `kind`, the one place an input declaring none
    /// gets it.
    pub fn soft_range_or_fallback(&self, kind: TypeKind) -> ValueRange {
        self.soft_range.unwrap_or(match kind {
            TypeKind::SignedNormalized => ValueRange::new(-1.0, 1.0),
            TypeKind::Integer => ValueRange::new(0.0, 10.0),
            _ => ValueRange::new(0.0, 1.0),
        })
    }
}

impl EditingHint {
    fn is_none(&self) -> bool {
        matches!(self, EditingHint::None)
    }
}
