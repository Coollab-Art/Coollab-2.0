use crate::ValueRange;
use crate::val_enum::EnumOption;
use serde::{Deserialize, Serialize};
use utils::FloatBits;

/// How a UI edits the values of an input: presentation only. What the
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

    /// Spanning `min..=max`.
    pub fn ranged(min: f64, max: f64) -> Self {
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

    pub fn step(&self) -> Option<f64> {
        self.step.map(|step| step.0)
    }
}

impl EditingHint {
    fn is_none(&self) -> bool {
        matches!(self, EditingHint::None)
    }
}
