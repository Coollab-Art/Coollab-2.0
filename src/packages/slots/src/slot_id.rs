use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use utils::{Result, is_snake_case, to_snake_case, user_error};

/// What names a slot for good: a saved value, a mapping and an OSC address
/// all find it by this, so it survives a renamed label. `[a-z][a-z0-9_]*`,
/// which is also a valid OSC address segment.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SlotId(String);

/// An enum option's id, which a saved value keeps instead of the option's
/// label or index. Same convention as [`SlotId`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OptionId(String);

macro_rules! impl_id {
    ($name:ident, $what:literal) => {
        impl $name {
            /// Errors unless `id` already follows the convention.
            pub fn new(id: impl Into<String>) -> Result<Self> {
                let id = id.into();
                if !follows_convention(&id) {
                    return Err(
                        user_error!(concat!("\"{}\" is not a valid ", $what, " id"), id).fix(
                            "use lowercase ASCII letters, digits and `_`, starting with a letter",
                        ),
                    );
                }
                Ok(Self(id))
            }

            /// `text` in any naming convention - another format's id
            /// (`inputImage`), a CSV header (`Target Position`) - converted to
            /// ours, deterministically ([`to_snake_case`]). A text starting
            /// with a digit gets an `n` prefix, one with no letter or digit
            /// gives `unnamed`. Two texts may give one id:
            /// [`Self::normalized_distinct`] keeps them apart.
            pub fn normalized_from(text: &str) -> Self {
                let words = to_snake_case(text);
                Self(match words.chars().next() {
                    None => "unnamed".to_owned(),
                    Some(first) if first.is_ascii_digit() => format!("n{words}"),
                    Some(_) => words,
                })
            }

            /// Normalizes each of `texts`, suffixing `_2`, `_3`... any id that
            /// repeats an earlier one or one of `taken`.
            pub fn normalized_distinct<'a>(
                texts: impl IntoIterator<Item = &'a str>,
                taken: &[Self],
            ) -> Vec<Self> {
                let mut used: HashSet<String> = taken.iter().map(|id| id.0.clone()).collect();
                texts
                    .into_iter()
                    .map(|text| {
                        let id = Self::normalized_free(text, |id| used.contains(id));
                        used.insert(id.0.clone());
                        id
                    })
                    .collect()
            }

            /// [`Self::normalized_distinct`] of one text.
            pub fn normalized_not_in(text: &str, taken: &[Self]) -> Self {
                Self::normalized_free(text, |id| taken.iter().any(|taken| taken.0 == id))
            }

            /// `text` normalized, suffixed `_2`, `_3`... until `is_used` says
            /// no.
            fn normalized_free(text: &str, is_used: impl Fn(&str) -> bool) -> Self {
                let base = Self::normalized_from(text).0;
                let mut id = base.clone();
                let mut suffix = 2;
                while is_used(&id) {
                    id = format!("{base}_{suffix}");
                    suffix += 1;
                }
                Self(id)
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = utils::Error;
            fn try_from(id: String) -> Result<Self> {
                Self::new(id)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({"type": "string", "pattern": "^[a-z][a-z0-9_]*$"})
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

impl_id!(SlotId, "slot");
impl_id!(OptionId, "option");

/// Snake case starting with a letter: what [`SlotId::normalized_from`] makes.
fn follows_convention(id: &str) -> bool {
    id.starts_with(|first: char| first.is_ascii_lowercase()) && is_snake_case(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_must_start_with_a_letter_and_hold_only_lowercase_digits_and_underscores() {
        assert!(SlotId::new("input_image2").is_ok());
        assert!(SlotId::new("").is_err());
        assert!(SlotId::new("_hidden").is_err());
        assert!(SlotId::new("2d").is_err());
        assert!(SlotId::new("inputImage").is_err());
        assert!(SlotId::new("with space").is_err());
        assert!(SlotId::new("dotted.member").is_err());
        assert!(SlotId::new("double__underscore").is_err());
    }

    #[test]
    fn normalizing_fixes_what_snake_case_alone_leaves_invalid() {
        assert_eq!(SlotId::normalized_from("3D Model").as_str(), "n3_d_model");
        assert_eq!(SlotId::normalized_from("--").as_str(), "unnamed");
    }

    /// A normalized id must itself be valid, whatever went in.
    #[test]
    fn normalizing_always_gives_a_valid_id() {
        for text in ["", "   ", "2d", "3D Model", "é", "__x__", "A", "inputImage"] {
            let id = SlotId::normalized_from(text);
            assert!(SlotId::new(id.as_str()).is_ok(), "{text:?} gave {id}");
        }
    }

    /// `myInput` and `my_input` are two ISF inputs but one normalized id.
    #[test]
    fn normalizing_several_texts_keeps_their_ids_apart() {
        let taken = [SlotId::new("output").unwrap()];
        let ids =
            SlotId::normalized_distinct(["myInput", "my_input", "output", "my input"], &taken);
        let ids: Vec<&str> = ids.iter().map(SlotId::as_str).collect();
        assert_eq!(ids, ["my_input", "my_input_2", "output_2", "my_input_3"]);
    }

    /// A Table's CSV written with its columns' ids as headers reads back
    /// with the same ids.
    #[test]
    fn a_text_that_is_an_id_gives_itself() {
        let ids = SlotId::normalized_distinct(["x_2", "x"], &[]);
        let ids: Vec<&str> = ids.iter().map(SlotId::as_str).collect();
        assert_eq!(ids, ["x_2", "x"]);
    }

    #[test]
    fn an_id_read_from_json_is_validated() {
        assert!(serde_json::from_str::<SlotId>("\"radius\"").is_ok());
        assert!(serde_json::from_str::<SlotId>("\"Radius\"").is_err());
    }
}
