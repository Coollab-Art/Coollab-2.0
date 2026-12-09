//! Debug options: named switches that turn on extra logging, a debug window or
//! a changed behaviour. Any crate declares its own with [`debug_options!`](crate::debug_options!) and
//! any code reads them without having them passed in - they are statics. The
//! app lists, shows and persists them. See `185-Debug Options.md`.

use crate::{Result, user_error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugOptionKind {
    /// Read by the code it changes: `if OPTION.is_on() { ... }`.
    Toggle,
    /// Shows a debug window while on, closed by switching it off.
    Window,
    /// One of several values, by name, the first its default - off: read with
    /// [`DebugOption::choice_as`]. For a setting of more than two values, which
    /// several toggles would let contradict each other.
    Choice(&'static [&'static str]),
}

/// What an option is set to, saved as and asked to take: a toggle's or a window's on or off, a
/// choice's value by name.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DebugOptionValue {
    Switch(bool),
    Choice(String),
}

impl fmt::Display for DebugOptionValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Switch(true) => write!(formatter, "on"),
            Self::Switch(false) => write!(formatter, "off"),
            Self::Choice(name) => write!(formatter, "{name}"),
        }
    }
}

/// Every option starts off, so "differs from its default" and "is on" are the
/// same question.
pub struct DebugOption {
    /// Dotted, prefixed by what it acts on - `preview.log_recompiles`. What
    /// the option is saved, searched and set by, so it outlives renaming the
    /// static.
    pub id: &'static str,
    pub kind: DebugOptionKind,
    /// The doc comment's lines, as `debug_options!` received them.
    doc_lines: &'static [&'static str],
    /// 0 off; a toggle's or a window's 1 on; a choice's, the index of its
    /// value.
    value: AtomicUsize,
}

impl DebugOption {
    /// Prefer [`debug_options!`](crate::debug_options!), which also lists the option in the block's
    /// `ALL`.
    pub const fn new(
        id: &'static str,
        kind: DebugOptionKind,
        doc_lines: &'static [&'static str],
    ) -> Self {
        Self {
            id,
            kind,
            doc_lines,
            value: AtomicUsize::new(0),
        }
    }

    /// Whether it differs from its default: a choice other than its first.
    pub fn is_on(&self) -> bool {
        self.value.load(Ordering::Relaxed) != 0
    }

    /// Back to its default: a choice to its first value.
    pub fn switch_off(&self) {
        self.value.store(0, Ordering::Relaxed);
    }

    /// A choice's value, by name; `None` for a toggle or a window.
    pub fn choice(&self) -> Option<&'static str> {
        let DebugOptionKind::Choice(choices) = self.kind else {
            return None;
        };
        choices.get(self.value.load(Ordering::Relaxed)).copied()
    }

    /// A choice declared from the enum `T` (`Choice<T>`), as its variant; `None` for a toggle or
    /// a window, or a choice declared from another enum with more values.
    pub fn choice_as<T: strum::IntoEnumIterator>(&self) -> Option<T> {
        let DebugOptionKind::Choice(_) = self.kind else {
            return None;
        };
        T::iter().nth(self.value.load(Ordering::Relaxed))
    }

    pub fn value(&self) -> DebugOptionValue {
        match self.choice() {
            Some(name) => DebugOptionValue::Choice(name.to_owned()),
            None => DebugOptionValue::Switch(self.is_on()),
        }
    }

    /// Every value it takes, its default first.
    pub fn values(&self) -> Vec<DebugOptionValue> {
        match self.kind {
            DebugOptionKind::Choice(choices) => (choices.iter())
                .map(|choice| DebugOptionValue::Choice((*choice).to_owned()))
                .collect(),
            DebugOptionKind::Toggle | DebugOptionKind::Window => vec![
                DebugOptionValue::Switch(false),
                DebugOptionValue::Switch(true),
            ],
        }
    }

    /// A user error when it does not take `value`: a choice is set by name, a toggle or a window
    /// on or off.
    pub fn verify(&self, value: &DebugOptionValue) -> Result<()> {
        self.index_of(value).map(|_| ())
    }

    /// Sets it to `value`, refused as [`Self::verify`] refuses it.
    pub fn set_value(&self, value: &DebugOptionValue) -> Result<()> {
        let index = self.index_of(value)?;
        self.value.store(index, Ordering::Relaxed);
        Ok(())
    }

    fn index_of(&self, value: &DebugOptionValue) -> Result<usize> {
        match (self.kind, value) {
            (DebugOptionKind::Toggle | DebugOptionKind::Window, DebugOptionValue::Switch(on)) => {
                Ok(usize::from(*on))
            }
            (DebugOptionKind::Choice(choices), DebugOptionValue::Choice(name)) => {
                (choices.iter().position(|choice| choice == name)).ok_or_else(|| {
                    user_error!(
                        "the debug option `{}` takes one of {}, not `{name}`",
                        self.id,
                        choices.join(", ")
                    )
                })
            }
            (DebugOptionKind::Choice(choices), DebugOptionValue::Switch(_)) => Err(user_error!(
                "the debug option `{}` takes one of {}, not {value}",
                self.id,
                choices.join(", ")
            )),
            (DebugOptionKind::Toggle | DebugOptionKind::Window, DebugOptionValue::Choice(_)) => {
                Err(user_error!(
                    "the debug option `{}` takes true or false, not `{value}`",
                    self.id
                ))
            }
        }
    }

    /// The doc comment, as one paragraph.
    pub fn description(&self) -> String {
        self.doc_lines
            .iter()
            .map(|line| line.trim())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[doc(hidden)]
pub use strum as __strum;

/// Declares debug options as statics, each described by its doc comment, plus
/// `ALL`, every option of the block in declaration order. The id is what an
/// option is saved and set by, so renaming it forgets the saved value. A
/// package declares its own options with this macro, and the app chains its
/// `ALL` into its own list. A `#[cfg(...)]` after the doc comment leaves the
/// option out of the builds where it can't work. A choice is declared from an
/// enum deriving `strum::VariantNames` and `strum::EnumIter`, its values the
/// variants' names, its default the first, read with
/// [`DebugOption::choice_as`]:
///
/// ```
/// #[derive(strum::VariantNames, strum::EnumIter)]
/// #[strum(serialize_all = "snake_case")]
/// pub enum Filter {
///     AsAsked,
///     Nearest,
///     Linear,
/// }
///
/// utils::debug_options! {
///     /// Log each recompilation of the preview.
///     pub LOG_RECOMPILES: Toggle = "preview.log_recompiles";
///     /// How every texture is filtered.
///     pub FILTER: Choice<Filter> = "textures.filter";
/// }
/// assert_eq!(ALL.len(), 2);
/// assert_eq!(FILTER.choice(), Some("as_asked"));
/// ```
#[macro_export]
macro_rules! debug_options {
    ($(
        $(#[doc = $doc:literal])+
        $(#[cfg($cfg:meta)])?
        $visibility:vis $name:ident: $kind:ident $(<$choice:ty>)? = $id:literal;
    )*) => {
        $(
            $(#[doc = $doc])+
            $(#[cfg($cfg)])?
            $visibility static $name: $crate::DebugOption = $crate::DebugOption::new(
                $id,
                $crate::DebugOptionKind::$kind $((
                    <$choice as $crate::__strum::VariantNames>::VARIANTS
                ))?,
                &[$($doc),+],
            );
        )*

        /// Every debug option this block declares (in this build).
        pub static ALL: &[&$crate::DebugOption] = &[$($(#[cfg($cfg)])? &$name),*];
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    mod declared {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, strum::VariantNames, strum::EnumIter)]
        #[strum(serialize_all = "snake_case")]
        pub enum Third {
            Off,
            AValue,
            B,
        }

        crate::debug_options! {
            /// First line,
            /// second line.
            pub FIRST: Toggle = "test.first";
            /// A window.
            pub SECOND: Window = "test.second";
            /// A choice.
            pub THIRD: Choice<Third> = "test.third";
        }
    }

    #[test]
    fn the_block_lists_its_options_with_their_doc_comments() {
        let ids: Vec<&str> = declared::ALL.iter().map(|option| option.id).collect();
        assert_eq!(ids, ["test.first", "test.second", "test.third"]);
        assert_eq!(declared::FIRST.description(), "First line, second line.");
        assert_eq!(declared::SECOND.kind, DebugOptionKind::Window);
    }

    /// A choice is on away from its first value, set by its variant's name and read as the
    /// variant; on or off is refused, as no value of it is "on".
    #[test]
    fn a_choice_is_set_by_name_and_off_at_its_first_value() {
        use declared::Third;
        let option = &declared::THIRD;
        assert_eq!(option.choice_as(), Some(Third::Off));
        let named = |name: &str| DebugOptionValue::Choice(name.to_owned());
        option.set_value(&named("a_value")).unwrap();
        assert!(option.is_on());
        assert_eq!(option.choice_as(), Some(Third::AValue));
        option.set_value(&named("b")).unwrap();
        assert_eq!(option.choice_as(), Some(Third::B));
        assert!(option.set_value(&named("c")).is_err());
        assert!(option.set_value(&DebugOptionValue::Switch(true)).is_err());
        assert_eq!(option.choice_as(), Some(Third::B));
        option.switch_off();
        assert_eq!(option.choice(), Some("off"));
        assert!(!option.is_on());
    }

    #[test]
    fn a_toggle_takes_on_or_off_only() {
        let option = &declared::FIRST;
        option.set_value(&DebugOptionValue::Switch(true)).unwrap();
        assert_eq!(option.value(), DebugOptionValue::Switch(true));
        assert!(
            option
                .verify(&DebugOptionValue::Choice("on".to_owned()))
                .is_err()
        );
        option.switch_off();
    }
}
