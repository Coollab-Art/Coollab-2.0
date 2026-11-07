//! Debug options: named switches that turn on extra logging, a debug window or
//! a changed behaviour. Any crate declares its own with [`debug_options!`] and
//! any code reads them without having them passed in - they are statics. The
//! app lists, shows and persists them. See `185-Debug Options.md`.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugOptionKind {
    /// Read by the code it changes: `if OPTION.is_on() { ... }`.
    Toggle,
    /// Shows a debug window while on, closed by switching it off.
    Window,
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
    value: AtomicBool,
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
            value: AtomicBool::new(false),
        }
    }

    pub fn is_on(&self) -> bool {
        self.value.load(Ordering::Relaxed)
    }

    pub fn set(&self, on: bool) {
        self.value.store(on, Ordering::Relaxed);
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
/// option out of the builds where it can't work:
///
/// ```
/// utils::debug_options! {
///     /// Log each recompilation of the preview.
///     pub LOG_RECOMPILES: Toggle = "preview.log_recompiles";
/// }
/// assert_eq!(ALL.len(), 1);
/// ```
#[macro_export]
macro_rules! debug_options {
    ($(
        $(#[doc = $doc:literal])+
        $(#[cfg($cfg:meta)])?
        $visibility:vis $name:ident: $kind:ident = $id:literal;
    )*) => {
        $(
            $(#[doc = $doc])+
            $(#[cfg($cfg)])?
            $visibility static $name: $crate::DebugOption = $crate::DebugOption::new(
                $id,
                $crate::DebugOptionKind::$kind,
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
        }
    }

    #[test]
    fn the_block_lists_its_options_with_their_doc_comments() {
        let ids: Vec<&str> = declared::ALL.iter().map(|option| option.id).collect();
        assert_eq!(ids, ["test.first", "test.second"]);
        assert_eq!(declared::FIRST.description(), "First line, second line.");
        assert_eq!(declared::SECOND.kind, DebugOptionKind::Window);
    }
}
