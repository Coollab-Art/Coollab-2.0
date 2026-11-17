use serde::{Deserialize, Serialize};
use std::fmt;
use utils::{Result, user_error};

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
            /// ours, deterministically. Two texts may give one id: resolving
            /// that is the caller's, which sees them all.
            pub fn normalized_from(text: &str) -> Self {
                Self(normalized(text))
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

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

impl_id!(SlotId, "slot");
impl_id!(OptionId, "option");

fn follows_convention(id: &str) -> bool {
    let mut characters = id.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && characters.all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
}

/// Words are split at separators, at a lowercase-to-uppercase step
/// (`inputImage`), and before the last capital of a run followed by a
/// lowercase letter (`URLPath` -> `url_path`); everything that is not an ASCII
/// letter or digit is a separator.
fn normalized(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for (index, &character) in characters.iter().enumerate() {
        if !character.is_ascii_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            let starts_a_word = character.is_ascii_uppercase()
                && previous.is_some_and(|previous| {
                    let next_is_lowercase = characters
                        .get(index + 1)
                        .is_some_and(char::is_ascii_lowercase);
                    previous.is_ascii_lowercase()
                        || previous.is_ascii_digit()
                        || (previous.is_ascii_uppercase() && next_is_lowercase)
                });
            if starts_a_word && !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            current.push(character.to_ascii_lowercase());
        }
        previous = Some(character);
    }
    if !current.is_empty() {
        words.push(current);
    }
    let joined = words.join("_");
    match joined.chars().next() {
        None => "unnamed".to_owned(),
        Some(first) if first.is_ascii_digit() => format!("n{joined}"),
        Some(_) => joined,
    }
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
    }

    /// The conversions the ISF importer and the CSV import rely on.
    #[test]
    fn normalizing_splits_words_at_case_changes_and_separators() {
        let normalized = |text| SlotId::normalized_from(text).as_str().to_owned();
        assert_eq!(normalized("inputImage"), "input_image");
        assert_eq!(normalized("Target Position"), "target_position");
        assert_eq!(normalized("URLPath"), "url_path");
        assert_eq!(normalized("INPUT2"), "input2");
        assert_eq!(normalized("input_Image"), "input_image");
        assert_eq!(normalized("  spaced -- out  "), "spaced_out");
        assert_eq!(normalized("blur2Radius"), "blur2_radius");
    }

    /// A normalized id must itself be valid, whatever went in.
    #[test]
    fn normalizing_always_gives_a_valid_id() {
        for text in ["", "   ", "2d", "3D Model", "é", "__x__", "A"] {
            let id = SlotId::normalized_from(text);
            assert!(SlotId::new(id.as_str()).is_ok(), "{text:?} gave {id}");
        }
    }

    #[test]
    fn an_id_read_from_json_is_validated() {
        assert!(serde_json::from_str::<SlotId>("\"radius\"").is_ok());
        assert!(serde_json::from_str::<SlotId>("\"Radius\"").is_err());
    }
}
