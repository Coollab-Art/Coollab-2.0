use crate::value::{Value, ValueRef, ValueWithMetadata};
use serde::{Deserialize, Serialize};
use std::hash::Hasher;
use utils::{OptionExt, Result, user_error};

/// The currently-selected enum value. Unlike a metadata [`EnumOption`] (a
/// fully-defined dropdown entry, always both fields), a *selected value* may
/// know only one field: a rust-native enum is identified by its **label**
/// (`as_int` is `None` - its int is a meaningless position artifact), while an
/// ISF value is mostly identified by its **int** sent to the shader (`as_string` is
/// `None` for an off-list int). Resolving a missing field needs the metadata.
/// See `86-Enum Value Model.md` (and `58-MIDI Controller.md`, `85-IrGraph and OpList.md`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct EnumValue {
    as_int: Option<i64>,
    as_string: Option<String>,
}

impl EnumValue {
    /// Selects `options[index]` (by position); both fields known. An index is
    /// always expected to be valid - out of range is a programming error, so this
    /// returns `Err` and constructs nothing. Message is relative so the caller can
    /// prefix the variable name.
    pub fn from_index(index: usize, options: &[EnumOption]) -> Result<Self> {
        match options.get(index) {
            Some(option) => Ok(Self::from_option(option)),
            None => Err(user_error!(
                "has no option at index {index} (only {} options)",
                options.len()
            )),
        }
    }

    pub fn from_option(option: &EnumOption) -> Self {
        Self {
            as_int: Some(option.as_int),
            as_string: Some(option.as_string.clone()),
        }
    }

    /// A label with no int - the deliberate choice for a rust-native enum
    /// (label-canonical) or a bare `Value` with no option list at hand. To select
    /// a label *against* a known dropdown (resolving its int), use [`from_label`].
    pub fn label_only(label: impl Into<String>) -> Self {
        Self {
            as_int: None,
            as_string: Some(label.into()),
        }
    }

    /// Selects by label, resolving its int from `options`. An off-list label is
    /// *kept* with `as_int: None`. Returns `Err` only when more than one option shares the
    /// label: the int is then unresolvable, so the caller must select by value or
    /// index instead. Message is relative so the caller can prefix the variable name.
    pub fn from_label(label: &str, options: &[EnumOption]) -> Result<Self> {
        let mut matches = options.iter().filter(|option| option.as_string == label);
        let first = matches.next();
        if first.is_some() && matches.next().is_some() {
            return Err(user_error!(
                "has more than one option labeled '{label}'; select by value or index instead"
            ));
        }
        Ok(Self {
            as_int: first.map(|option| option.as_int),
            as_string: Some(label.to_owned()),
        })
    }

    /// Selects by underlying int (the value sent to shaders), resolving its label
    /// from `options` (`None` when off-list). An off-list int is *kept*, not
    /// rejected: the ISF spec passes it to the shader anyways. Duplicate
    /// ints resolve to the first match's label (the label is display-only; the
    /// shader reads the int either way).
    pub fn from_int(as_int: i64, options: &[EnumOption]) -> Self {
        let as_string = options
            .iter()
            .find(|option| option.as_int == as_int)
            .map(|option| option.as_string.clone());
        Self {
            as_int: Some(as_int),
            as_string,
        }
    }

    /// The underlying int sent to shaders, if known. `None` for a label-only
    /// selection (a rust-native enum, or a label with no matching option).
    pub fn as_int(&self) -> Option<i64> {
        self.as_int
    }

    /// The selected label, if known. `None` for an int-only selection (an
    /// off-list int with no matching option).
    pub fn as_str(&self) -> Option<&str> {
        self.as_string.as_deref()
    }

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
                crate::value::hash_text(label, hasher);
            }
            None => hasher.write_u8(0),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct EnumOption {
    pub as_int: i64,
    pub as_string: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct EnumMetadata {
    pub default: EnumValue,
    pub identity: Option<EnumValue>,
    pub options: Vec<EnumOption>,
}

impl EnumMetadata {
    pub fn default_value(&self) -> EnumValue {
        self.default.clone()
    }
}

// Deliberately no `Default for EnumMetadata`: the options are the value's
// domain, and a dropdown with none is meaningless. Build metadata from the
// options (or via `EnumValueBridge::dropdown_metadata`).

/// Bridges a Rust enum to its `ValueWithMetadata::Enum` representation in both
/// directions, so the two can't drift: the enum is the single source of truth
/// for the dropdown's labels. Derive it with `#[derive(EnumValueBridge)]`,
/// not by hand. A rust-native enum is **label-canonical**: its values are
/// label-only (no int), and it resolves back via `from_label`.
pub trait EnumValueBridge: Sized + Copy + PartialEq + 'static {
    /// The enum's type name, for error messages.
    const NAME: &'static str;
    /// All variants, in dropdown order.
    fn variants() -> &'static [Self];
    /// The variant's Rust identifier - also the key `from_label` matches on.
    fn label(self) -> &'static str;
    fn from_label(label: &str) -> Option<Self>;

    /// The dropdown entries built from this enum's variants, in order (labels
    /// are the variant names).
    fn dropdown_options() -> Vec<EnumOption> {
        Self::variants()
            .iter()
            .enumerate()
            .map(|(index, variant)| EnumOption {
                as_int: index as i64,
                as_string: variant.label().to_owned(),
            })
            .collect()
    }

    /// Dropdown metadata with the first variant selected as the default - what
    /// a pin of this enum type carries. The options are always derived here,
    /// never supplied per pin: `resolve` matches labels back against
    /// `variants()`, so a hand-written list could not round-trip. `None` for an
    /// uninhabited enum (no variant to default to).
    fn dropdown_metadata() -> Option<EnumMetadata> {
        let options = Self::dropdown_options();
        let default = EnumValue::from_option(options.first()?);
        Some(EnumMetadata {
            default,
            identity: None,
            options,
        })
    }

    /// An `Enum` value selected at `self` (label-only), with dropdown metadata
    /// built from this enum's variants (labels are the variant names).
    fn to_value_with_metadata(self) -> ValueWithMetadata {
        let metadata = EnumMetadata {
            default: EnumValue::label_only(self.label()),
            identity: None,
            options: Self::dropdown_options(),
        };
        ValueWithMetadata::Enum(EnumValue::label_only(self.label()), metadata)
    }

    /// A label-only `Value::Enum` selected at `self`, no metadata - for a
    /// `Operand::Constant`. Use [`to_value_with_metadata`](Self::to_value_with_metadata) when the
    /// dropdown metadata is also needed (e.g. a read of the value store).
    fn to_value(self) -> Value {
        Value::Enum(EnumValue::label_only(self.label()))
    }

    /// Resolve an enum value back to the Rust enum, by label - no metadata needed
    /// (the value carries its label). The error (relative, so the caller can
    /// prefix the variable name) covers a non-`Enum` value, an int-only value (no
    /// label), and a label that isn't a variant (listing the valid options).
    fn from_value<'a>(value: impl Into<ValueRef<'a>>) -> Result<Self> {
        let ValueRef::Enum(enum_value) = value.into() else {
            return Err(user_error!("is not an Enum value"));
        };
        Self::resolve(enum_value)
    }

    fn resolve(enum_value: &EnumValue) -> Result<Self> {
        let options = || {
            Self::variants()
                .iter()
                .map(|&variant| variant.label())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match enum_value.as_str() {
            Some(label) => Self::from_label(label).with_context(|| {
                format!(
                    "value '{label}' is not a valid option (expected one of: {})",
                    options()
                )
            }),
            None => Err(user_error!(
                "is an int-only value with no label (expected one of: {})",
                options()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_options(values: &[(i64, &str)]) -> Vec<EnumOption> {
        values
            .iter()
            .map(|(as_int, as_string)| EnumOption {
                as_int: *as_int,
                as_string: (*as_string).to_string(),
            })
            .collect()
    }

    #[test]
    fn from_index_resolves_underlying_int() {
        let options = make_options(&[(10, "ten"), (20, "twenty"), (30, "thirty")]);
        assert_eq!(
            EnumValue::from_index(0, &options).unwrap().as_int(),
            Some(10)
        );
        assert_eq!(
            EnumValue::from_index(1, &options).unwrap().as_int(),
            Some(20)
        );
        assert_eq!(
            EnumValue::from_index(2, &options).unwrap().as_int(),
            Some(30)
        );
    }

    #[test]
    fn from_index_out_of_bounds_errors() {
        let options = make_options(&[(0, "zero")]);
        assert!(EnumValue::from_index(5, &options).is_err());
    }

    #[test]
    fn from_int_matches_underlying_value_not_index() {
        // Underlying ints differ from positions, so by-value and by-index pick
        // different options.
        let options = make_options(&[(10, "ten"), (20, "twenty")]);
        let value = EnumValue::from_int(20, &options);
        assert_eq!(value.as_int(), Some(20));
        assert_eq!(value.as_str(), Some("twenty"));
    }

    #[test]
    fn from_int_off_list_value_is_kept() {
        // ISF spec: an off-list int still reaches the shader (its `else` branch).
        // So the value keeps the int and the label becomes None.
        let options = make_options(&[(10, "ten")]);
        let value = EnumValue::from_int(99, &options);
        assert_eq!(value.as_int(), Some(99)); // kept, so the shader sees it
        assert_eq!(value.as_str(), None);
    }

    #[test]
    fn from_label_resolves_underlying_int() {
        let options = make_options(&[(10, "ten"), (20, "twenty")]);
        let value = EnumValue::from_label("twenty", &options).unwrap();
        assert_eq!(value.as_int(), Some(20));
        assert_eq!(value.as_str(), Some("twenty"));
    }

    #[test]
    fn from_label_off_list_is_kept() {
        let options = make_options(&[(10, "ten")]);
        let value = EnumValue::from_label("missing", &options).unwrap();
        assert_eq!(value.as_str(), Some("missing")); // kept
        assert_eq!(value.as_int(), None); // no int -> shader else branch
    }

    #[test]
    fn from_label_errors_when_ambiguous() {
        // Two options share the label "dup" with differing ints - the int is
        // unresolvable, so selecting by label must error.
        let options = make_options(&[(10, "dup"), (20, "dup")]);
        assert!(EnumValue::from_label("dup", &options).is_err());
    }
}
