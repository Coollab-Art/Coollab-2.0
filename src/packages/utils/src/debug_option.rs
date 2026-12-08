//! Debug options: named switches that turn on extra logging, a debug window or
//! a changed behaviour. Any crate declares its own with [`debug_options!`] and
//! any code reads them without having them passed in - they are statics. The
//! app lists, shows and persists them. See `185-Debug Options.md`.

use crate::{Result, user_error};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugOptionKind {
    /// Read by the code it changes: `if OPTION.is_on() { ... }`.
    Toggle,
    /// Shows a debug window while on, closed by switching it off.
    Window,
    /// One of several values, by name, the first its default - off: read with
    /// [`DebugOption::choice`]. For a setting of more than two values, which
    /// several toggles would let contradict each other.
    Choice(&'static [&'static str]),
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
    /// Prefer [`debug_options!`], which also lists the option in the block's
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

    /// A choice back to its default when `on` is false; refused by a choice
    /// when true, as no value of it is "on" - set it with [`Self::set_choice`].
    pub fn set(&self, on: bool) {
        match (self.kind, on) {
            (DebugOptionKind::Choice(_), true) => {}
            (_, on) => self.value.store(usize::from(on), Ordering::Relaxed),
        }
    }

    /// A choice's value, by name; `None` for a toggle or a window.
    pub fn choice(&self) -> Option<&'static str> {
        let DebugOptionKind::Choice(choices) = self.kind else {
            return None;
        };
        choices.get(self.value.load(Ordering::Relaxed)).copied()
    }

    /// Sets a choice to its value named `name`.
    pub fn set_choice(&self, name: &str) -> Result<()> {
        let DebugOptionKind::Choice(choices) = self.kind else {
            return Err(user_error!(
                "the debug option `{}` takes on or off",
                self.id
            ));
        };
        let index = (choices.iter().position(|choice| *choice == name)).ok_or_else(|| {
            user_error!(
                "the debug option `{}` takes one of {}, not `{name}`",
                self.id,
                choices.join(", ")
            )
        })?;
        self.value.store(index, Ordering::Relaxed);
        Ok(())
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

/// Declares debug options as statics, each described by its doc comment, plus
/// `ALL`, every option of the block in declaration order. The id is what an
/// option is saved and set by, so renaming it forgets the saved value. A
/// package declares its own options with this macro, and the app chains its
/// `ALL` into its own list. A `#[cfg(...)]` after the doc comment leaves the
/// option out of the builds where it can't work. A choice lists its values,
/// its default first:
///
/// ```
/// utils::debug_options! {
///     /// Log each recompilation of the preview.
///     pub LOG_RECOMPILES: Toggle = "preview.log_recompiles";
///     /// How every texture is filtered.
///     pub FILTER: Choice("as_asked", "nearest", "linear") = "textures.filter";
/// }
/// assert_eq!(ALL.len(), 2);
/// ```
#[macro_export]
macro_rules! debug_options {
    ($(
        $(#[doc = $doc:literal])+
        $(#[cfg($cfg:meta)])?
        $visibility:vis $name:ident: $kind:ident $(($($choice:literal),+ $(,)?))? = $id:literal;
    )*) => {
        $(
            $(#[doc = $doc])+
            $(#[cfg($cfg)])?
            $visibility static $name: $crate::DebugOption = $crate::DebugOption::new(
                $id,
                $crate::DebugOptionKind::$kind $((&[$($choice),+]))?,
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
        crate::debug_options! {
            /// First line,
            /// second line.
            pub FIRST: Toggle = "test.first";
            /// A window.
            pub SECOND: Window = "test.second";
            /// A choice.
            pub THIRD: Choice("off", "a", "b") = "test.third";
        }
    }

    #[test]
    fn the_block_lists_its_options_with_their_doc_comments() {
        let ids: Vec<&str> = declared::ALL.iter().map(|option| option.id).collect();
        assert_eq!(ids, ["test.first", "test.second", "test.third"]);
        assert_eq!(declared::FIRST.description(), "First line, second line.");
        assert_eq!(declared::SECOND.kind, DebugOptionKind::Window);
    }

    /// A choice is on away from its first value, and switched off back to it.
    #[test]
    fn a_choice_is_set_by_name_and_off_at_its_first_value() {
        let option = &declared::THIRD;
        assert_eq!(option.choice(), Some("off"));
        option.set_choice("b").unwrap();
        assert!(option.is_on());
        assert_eq!(option.choice(), Some("b"));
        assert!(option.set_choice("c").is_err());
        option.set(true);
        assert_eq!(option.choice(), Some("b"), "no value of a choice is `on`");
        option.set(false);
        assert_eq!(option.choice(), Some("off"));
        assert!(!option.is_on());
    }
}
