use crate::value::{Value, ValueWithMetadata};
use serde::{Deserialize, Serialize};
use std::hash::Hasher;

/// The currently-selected enum value. Unlike a metadata [`EnumOption`] (a
/// fully-defined dropdown entry, always both fields), a *selected value* may
/// know only one field: a rust-native enum is identified by its **label**
/// (`as_int` is `None` - its int is a meaningless position artifact), while an
/// ISF value is mostly identified by its **int** sent to the shader (`as_string` is
/// `None` for an off-list int). Resolving a missing field needs the metadata.
/// See `86-Enum Value Model.md` (and `58-MIDI Controller.md`, `85-IrGraph and OpList.md`).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnumValue {
    as_int: Option<i32>,
    as_string: Option<String>,
}

impl EnumValue {
    pub fn from_option(option: &EnumOption) -> Self {
        Self {
            as_int: Some(option.as_int),
            as_string: Some(option.as_string.clone()),
        }
    }

    pub fn from_label(label: impl Into<String>) -> Self {
        Self {
            as_int: None,
            as_string: Some(label.into()),
        }
    }

    /// Selects `metadata.values[index]` (by position); both fields known. Out of
    /// range yields an empty selection (both `None`) - callers taking an external
    /// index use [`set_from_index`](Self::set_from_index) to surface the mistake.
    pub fn from_index(index: usize, metadata: &EnumMetadata) -> Self {
        match metadata.values.get(index) {
            Some(option) => Self::from_option(option),
            None => Self {
                as_int: None,
                as_string: None,
            },
        }
    }

    /// The underlying int sent to shaders, if known. `None` for a label-only
    /// selection (a Coollab-native enum, or a label with no matching option).
    pub fn as_int(&self) -> Option<i32> {
        self.as_int
    }

    /// The selected label, if known. `None` for an int-only selection (an
    /// off-list int with no matching option).
    pub fn as_str(&self) -> Option<&str> {
        self.as_string.as_deref()
    }

    /// Selects `metadata.values[index]` (by position). An out-of-range index
    /// **clears** the selection (both fields `None`) and returns `Err`: there's
    /// no option to select, but - per the permissive model - an empty selection
    /// still drives the shader's `else` branch (via the UBO fallback) rather than
    /// failing. The caller surfaces the `Err` to flag the likely mistake.
    pub fn set_from_index(&mut self, index: usize, metadata: &EnumMetadata) -> Result<(), String> {
        match metadata.values.get(index) {
            Some(option) => {
                *self = Self::from_option(option);
                Ok(())
            }
            None => {
                *self = Self {
                    as_int: None,
                    as_string: None,
                };
                Err(format!(
                    "has no option at index {index} (only {} options)",
                    metadata.values.len()
                ))
            }
        }
    }

    /// Sets the value to `as_int` (the value sent to shaders - distinct from the
    /// position `index`), resolving its label from `metadata` (`None` when
    /// off-list). **Always sets**: the ISF spec passes the int to the shader even
    /// when it isn't a listed option (the shader's `else` branch handles it).
    /// Returns `Err` describing the off-list value so the caller can surface the
    /// likely mistake - the value is set regardless. Message is relative so the
    /// caller can prefix the variable name.
    pub fn set_from_int(&mut self, as_int: i32, metadata: &EnumMetadata) -> Result<(), String> {
        let label = metadata
            .values
            .iter()
            .find(|option| option.as_int == as_int)
            .map(|option| option.as_string.clone());
        let matched = label.is_some();
        *self = Self {
            as_int: Some(as_int),
            as_string: label,
        };
        if matched {
            Ok(())
        } else {
            Err(format!(
                "has no option with value {as_int} (valid values: {})",
                int_list(metadata)
            ))
        }
    }

    /// Sets the value to the option labeled `label`, resolving its int from
    /// `metadata` (`None` when off-list - a label with no real int). **Always
    /// sets**, symmetric with `set_from_int`; returns `Err` so the caller can
    /// surface the off-list label. A missing int drives the shader's `else`
    /// branch. When labels are duplicated, use `set_from_index` to disambiguate.
    pub fn set_from_label(&mut self, label: &str, metadata: &EnumMetadata) -> Result<(), String> {
        let as_int = metadata
            .values
            .iter()
            .find(|option| option.as_string == label)
            .map(|option| option.as_int);
        let matched = as_int.is_some();
        *self = Self {
            as_int,
            as_string: Some(label.to_owned()),
        };
        if matched {
            Ok(())
        } else {
            Err(format!(
                "has no option labeled '{label}' (valid labels: {})",
                label_list(metadata)
            ))
        }
    }

    /// Restores a full stored selection (a saved/serialized value): sets both
    /// fields from `option`. **Always sets** (the shader still receives the int);
    /// returns `Err` when no current option matches `option` on both int and
    /// label - the int and label disagree about which option this is (a stale
    /// saved value, or metadata that changed incompatibly).
    pub fn set_from_option(
        &mut self,
        option: &EnumOption,
        metadata: &EnumMetadata,
    ) -> Result<(), String> {
        *self = Self::from_option(option);
        let matches_both = metadata.values.iter().any(|candidate| {
            candidate.as_int == option.as_int && candidate.as_string == option.as_string
        });
        if matches_both {
            Ok(())
        } else {
            Err(format!(
                "has no option matching both value {} and label '{}' (valid options: {})",
                option.as_int,
                option.as_string,
                option_list(metadata)
            ))
        }
    }

    pub fn cycle(&mut self, metadata: &EnumMetadata) {
        if metadata.values.is_empty() {
            return;
        }
        let current = self.current_index(metadata).unwrap_or(0);
        let next = (current + 1) % metadata.values.len();
        *self = Self::from_option(&metadata.values[next]);
    }

    /// Position of the selected option in `metadata.values`, matched by label
    /// when the label is known else by int. Used by editor-side operations
    /// (cycle, dropdown highlight).
    pub fn current_index(&self, metadata: &EnumMetadata) -> Option<usize> {
        if let Some(label) = self.as_string.as_deref()
            && let Some(position) = metadata.values.iter().position(|o| o.as_string == label)
        {
            return Some(position);
        }
        let as_int = self.as_int?;
        metadata.values.iter().position(|o| o.as_int == as_int)
    }

    /// Feeds the selection into `hasher` for cache invalidation - both fields, so
    /// a change to either invalidates. Safe without metadata (the value carries
    /// its own fields).
    pub fn hash_into(&self, hasher: &mut dyn Hasher) {
        match self.as_int {
            Some(as_int) => {
                hasher.write_u8(1);
                hasher.write(&as_int.to_ne_bytes());
            }
            None => hasher.write_u8(0),
        }
        match &self.as_string {
            Some(label) => {
                hasher.write_u8(1);
                hasher.write(label.as_bytes());
            }
            None => hasher.write_u8(0),
        }
    }
}

fn int_list(metadata: &EnumMetadata) -> String {
    metadata
        .values
        .iter()
        .map(|option| option.as_int.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn label_list(metadata: &EnumMetadata) -> String {
    metadata
        .values
        .iter()
        .map(|option| option.as_string.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn option_list(metadata: &EnumMetadata) -> String {
    metadata
        .values
        .iter()
        .map(|option| format!("{}='{}'", option.as_int, option.as_string))
        .collect::<Vec<_>>()
        .join(", ")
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
/// not by hand. A Coollab-native enum is **label-canonical**: its values are
/// label-only (no int), and it resolves back via `from_label`.
pub trait EnumValueBridge: Sized + Copy + PartialEq + 'static {
    /// All variants, in dropdown order.
    fn variants() -> &'static [Self];
    /// The variant's Rust identifier - also the key `from_label` matches on.
    fn label(self) -> &'static str;
    fn from_label(label: &str) -> Option<Self>;

    /// An `Enum` value selected at `self` (label-only), with dropdown metadata
    /// built from this enum's variants (labels are the variant names).
    fn to_enum_value(self) -> ValueWithMetadata {
        let values: Vec<EnumOption> = Self::variants()
            .iter()
            .enumerate()
            .map(|(index, variant)| EnumOption {
                as_int: index as i32,
                as_string: variant.label().to_owned(),
            })
            .collect();
        let default = Self::variants()
            .iter()
            .position(|v| *v == self)
            .unwrap_or(0);
        let metadata = EnumMetadata {
            default,
            identity: None,
            values,
        };
        ValueWithMetadata::Enum(EnumValue::from_label(self.label()), metadata)
    }

    /// A label-only `Value::Enum` selected at `self`, no metadata - for a
    /// `DataSource::Constant`. Use [`to_enum_value`](Self::to_enum_value) when the
    /// dropdown metadata is also needed (e.g. a Blackboard variable).
    fn to_value(self) -> Value {
        Value::Enum(EnumValue::from_label(self.label()))
    }

    /// Resolve a `Value::Enum` back to the Rust enum, by label - no metadata
    /// needed (the value carries its label). The error (relative, so the caller
    /// can prefix the variable name) covers a non-`Enum` value, an int-only value
    /// (no label), and a label that isn't a variant (listing the valid options).
    fn from_value(value: &Value) -> Result<Self, String> {
        let Value::Enum(enum_value) = value else {
            return Err("is not an Enum value".to_owned());
        };
        Self::resolve(enum_value)
    }

    /// Like [`from_value`](Self::from_value) but for a blackboard
    /// `ValueWithMetadata` (the metadata is ignored - the value carries its label).
    fn from_enum_value(value: &ValueWithMetadata) -> Result<Self, String> {
        let ValueWithMetadata::Enum(enum_value, _) = value else {
            return Err("is not an Enum value".to_owned());
        };
        Self::resolve(enum_value)
    }

    fn resolve(enum_value: &EnumValue) -> Result<Self, String> {
        let options = || {
            Self::variants()
                .iter()
                .map(|&variant| variant.label())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match enum_value.as_str() {
            Some(label) => Self::from_label(label).ok_or_else(|| {
                format!(
                    "value '{label}' is not a valid option (expected one of: {})",
                    options()
                )
            }),
            None => Err(format!(
                "is an int-only value with no label (expected one of: {})",
                options()
            )),
        }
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
    fn from_index_resolves_underlying_int() {
        let meta = make_meta(&[(10, "ten"), (20, "twenty"), (30, "thirty")]);
        assert_eq!(EnumValue::from_index(0, &meta).as_int(), Some(10));
        assert_eq!(EnumValue::from_index(1, &meta).as_int(), Some(20));
        assert_eq!(EnumValue::from_index(2, &meta).as_int(), Some(30));
    }

    #[test]
    fn from_index_out_of_bounds_is_empty() {
        let meta = make_meta(&[(0, "zero")]);
        let value = EnumValue::from_index(5, &meta);
        assert_eq!(value.as_int(), None);
        assert_eq!(value.as_str(), None);
    }

    #[test]
    fn cycle_wraps_around() {
        let meta = make_meta(&[(0, "a"), (1, "b"), (2, "c")]);
        let mut value = EnumValue::from_index(0, &meta);
        value.cycle(&meta);
        assert_eq!(value.as_str(), Some("b"));
        value.cycle(&meta);
        assert_eq!(value.as_str(), Some("c"));
        value.cycle(&meta);
        assert_eq!(value.as_str(), Some("a"));
    }

    #[test]
    fn cycle_on_empty_metadata_does_not_panic() {
        let meta = EnumMetadata::default();
        let mut value = EnumValue::from_index(0, &meta);
        value.cycle(&meta); // Would panic on `% 0` if guard was missing.
    }

    #[test]
    fn set_from_index_out_of_range_clears_and_advises() {
        let meta = make_meta(&[(10, "ten")]);
        let mut value = EnumValue::from_index(0, &meta);
        assert!(value.set_from_index(3, &meta).is_err());
        // Cleared to an empty selection - drives the shader's else branch.
        assert_eq!(value.as_int(), None);
        assert_eq!(value.as_str(), None);
    }

    #[test]
    fn set_from_int_matches_underlying_value_not_index() {
        // Underlying ints differ from positions, so by-value and by-index pick
        // different options - the reason both setters exist.
        let meta = make_meta(&[(10, "ten"), (20, "twenty")]);
        let mut value = EnumValue::from_index(0, &meta);
        value.set_from_int(20, &meta).unwrap();
        assert_eq!(value.as_int(), Some(20));
        assert_eq!(value.as_str(), Some("twenty"));
    }

    #[test]
    fn set_from_int_off_list_value_is_kept_but_advised() {
        // ISF spec: an off-list int still reaches the shader (its `else` branch).
        // So the value keeps the int, the label becomes None, and the caller is
        // advised via Err.
        let meta = make_meta(&[(10, "ten")]);
        let mut value = EnumValue::from_index(0, &meta);
        assert!(value.set_from_int(99, &meta).is_err());
        assert_eq!(value.as_int(), Some(99)); // kept, so the shader sees it
        assert_eq!(value.as_str(), None);
    }

    #[test]
    fn set_from_label_off_list_is_kept_but_advised() {
        let meta = make_meta(&[(10, "ten")]);
        let mut value = EnumValue::from_index(0, &meta);
        assert!(value.set_from_label("missing", &meta).is_err());
        assert_eq!(value.as_str(), Some("missing")); // kept
        assert_eq!(value.as_int(), None); // no int -> shader else branch
    }

    #[test]
    fn set_from_option_errors_when_int_and_label_disagree() {
        let meta = make_meta(&[(10, "ten"), (20, "twenty")]);
        let mut value = EnumValue::from_index(0, &meta);
        // int 10 belongs to "ten", label "twenty" belongs to 20 - no option
        // matches both, so this is the stale/inconsistent case.
        let mismatched = EnumOption {
            as_int: 10,
            as_string: "twenty".to_owned(),
        };
        assert!(value.set_from_option(&mismatched, &meta).is_err());

        // A consistent option (both fields agree) succeeds.
        let consistent = EnumOption {
            as_int: 20,
            as_string: "twenty".to_owned(),
        };
        value.set_from_option(&consistent, &meta).unwrap();
        assert_eq!(value.as_int(), Some(20));
    }
}
