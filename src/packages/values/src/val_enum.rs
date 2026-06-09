use crate::value::ValueWithMetadata;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumValue {
    index: usize,
}

impl EnumValue {
    pub fn new(index: usize) -> Self {
        Self { index }
    }

    pub fn set_index(&mut self, index: usize) {
        // TODO(Values) error if index is out of bounds
        self.index = index;
    }

    /// Returns a sentinel garbage value if `index` is out of bounds — never 0
    /// or -1, since those could collide with valid enum values.
    pub fn as_int(&self, metadata: &EnumMetadata) -> i32 {
        metadata
            .values
            .get(self.index)
            .map(|v| v.as_int)
            .unwrap_or(87435468) // Don't return 0 or -1 because these could be valid enum values
        // TODO(Values) log an error, shouldn't happen since set_index already does the check
    }

    pub fn as_str<'a>(&self, metadata: &'a EnumMetadata) -> &'a str {
        metadata
            .values
            .get(self.index)
            .map(|v| v.as_string.as_str())
            .unwrap_or("?") // TODO(Values) log an error, shouldn't happen since set_index already does the check
    }

    pub fn cycle(&mut self, metadata: &EnumMetadata) {
        if !metadata.values.is_empty() {
            self.index = (self.index + 1) % metadata.values.len();
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumOption {
    pub as_int: i32,
    pub as_string: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumMetadata {
    pub default: usize,
    pub identity: Option<usize>,
    pub values: Vec<EnumOption>,
}

#[allow(clippy::derivable_impls)]
impl Default for EnumMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            identity: None,
            values: Vec::new(),
        }
    }
}

/// Bridges a Rust enum to its `ValueWithMetadata::Enum` representation in both
/// directions, so the two can't drift: the enum is the single source of truth
/// for the dropdown's labels. Derive it with `#[derive(EnumValueBridge)]`,
/// not by hand.
pub trait EnumValueBridge: Sized + Copy + PartialEq + 'static {
    /// All variants, in dropdown order.
    fn variants() -> &'static [Self];
    /// The variant's Rust identifier - also the key `from_enum_value` matches on.
    fn label(self) -> &'static str;
    fn from_label(label: &str) -> Option<Self>;

    /// An `Enum` value selected at `self`, its dropdown values built from
    /// this enum's variants (labels are the variant names).
    fn to_enum_value(self) -> ValueWithMetadata {
        let values = Self::variants()
            .iter()
            .enumerate()
            .map(|(index, variant)| EnumOption {
                as_int: index as i32,
                as_string: variant.label().to_owned(),
            })
            .collect();
        let index = Self::variants()
            .iter()
            .position(|v| *v == self)
            .unwrap_or(0);
        ValueWithMetadata::Enum(
            EnumValue::new(index),
            EnumMetadata {
                default: index,
                identity: None,
                values,
            },
        )
    }

    /// Resolve an `Enum` value's current selection back to the Rust enum, by
    /// label. The error (relative, so the caller can prefix the variable name)
    /// covers both a non-`Enum` value and a label that isn't a variant, the
    /// latter listing the valid options.
    fn from_enum_value(value: &ValueWithMetadata) -> Result<Self, String> {
        let ValueWithMetadata::Enum(data, metadata) = value else {
            return Err("is not an Enum value".to_owned());
        };
        let label = data.as_str(metadata);
        Self::from_label(label).ok_or_else(|| {
            let options: Vec<&str> = Self::variants()
                .iter()
                .map(|&variant| variant.label())
                .collect();
            format!(
                "value '{label}' is not a valid option (expected one of: {})",
                options.join(", ")
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_meta(values: &[(i32, &str)]) -> EnumMetadata {
        EnumMetadata {
            default: 0,
            identity: None,
            values: values
                .iter()
                .map(|(as_int, as_string)| EnumOption {
                    as_int: *as_int,
                    as_string: (*as_string).to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn as_int_returns_value_at_index() {
        let meta = make_meta(&[(10, "ten"), (20, "twenty"), (30, "thirty")]);
        assert_eq!(EnumValue::new(0).as_int(&meta), 10);
        assert_eq!(EnumValue::new(1).as_int(&meta), 20);
        assert_eq!(EnumValue::new(2).as_int(&meta), 30);
    }

    #[test]
    fn as_int_out_of_bounds_avoids_valid_enum_values() {
        // Contract (per doc on as_int): the sentinel must not be 0 or -1,
        // since those are common valid enum int values that would silently
        // collide. The exact sentinel number is an implementation detail.
        let meta = make_meta(&[(0, "zero")]);
        let value = EnumValue::new(5).as_int(&meta);
        assert_ne!(value, 0);
        assert_ne!(value, -1);
    }

    #[test]
    fn cycle_wraps_around() {
        let meta = make_meta(&[(0, "a"), (1, "b"), (2, "c")]);
        let mut data = EnumValue::new(0);
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "b");
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "c");
        data.cycle(&meta);
        assert_eq!(data.as_str(&meta), "a");
    }

    #[test]
    fn cycle_on_empty_metadata_does_not_panic() {
        let meta = EnumMetadata::default();
        let mut data = EnumValue::new(0);
        data.cycle(&meta); // Would panic on `% 0` if guard was missing.
    }
}
