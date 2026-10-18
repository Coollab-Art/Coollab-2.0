//! How an error reads: one line for a log or a test (`Display`), the full
//! tree for a "Details" panel or a bug report (`details`, which `Debug` also
//! shows so a failing test says everything).

use super::{Error, ErrorKind};
use std::fmt::Write;

impl Error {
    /// Everything about the error, one fact per line: the chain, the kind,
    /// the fixes, the foreign cause, each child indented, the backtrace.
    pub fn details(&self) -> String {
        let mut out = String::new();
        self.write_details(&mut out, 0);
        out
    }

    fn write_details(&self, out: &mut String, depth: usize) {
        let indent = "  ".repeat(depth);
        let _ = writeln!(out, "{indent}{self}");
        match self.kind() {
            ErrorKind::User => {}
            ErrorKind::Internal => {
                let _ = writeln!(out, "{indent}  (internal error: this is a bug)");
            }
            ErrorKind::Unsupported => {
                let _ = writeln!(out, "{indent}  (not supported yet)");
            }
        }
        for fix in self.fixes() {
            let _ = writeln!(out, "{indent}  try: {fix}");
        }
        if let Some(source) = self.source() {
            // The foreign error's own chain, past the message already shown.
            let mut cause = source.source();
            while let Some(error) = cause {
                let _ = writeln!(out, "{indent}  caused by: {error}");
                cause = error.source();
            }
        }
        for child in self.children() {
            child.write_details(out, depth + 1);
        }
        if let Some(backtrace) = self.backtrace()
            && backtrace.status() == std::backtrace::BacktraceStatus::Captured
        {
            let _ = writeln!(out, "{indent}  backtrace:");
            for line in backtrace.to_string().lines() {
                let _ = writeln!(out, "{indent}    {line}");
            }
        }
    }
}

/// One line, outermost context first: `exporting image: writing 'a.png':
/// access denied`. A child's headline follows in brackets.
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for context in self.context_chain() {
            write!(formatter, "{context}: ")?;
        }
        write!(formatter, "{}", self.message())?;
        if !self.children().is_empty() {
            write!(formatter, " [")?;
            for (index, child) in self.children().iter().enumerate() {
                if index > 0 {
                    write!(formatter, "; ")?;
                }
                write!(formatter, "{child}")?;
            }
            write!(formatter, "]")?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A `{:?}` in a test failure or an `unwrap` says everything.
        formatter.write_str(self.details().trim_end())
    }
}

/// The adapter [`Error::into_std`] hands out.
pub(super) struct StdError(pub Error);

impl std::fmt::Display for StdError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl std::fmt::Debug for StdError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, formatter)
    }
}

impl std::error::Error for StdError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0
            .source()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{internal_error, user_error};

    #[test]
    fn display_reads_outermost_context_first() {
        let error = user_error!("access denied")
            .context("writing 'a.png'")
            .context("exporting image");
        assert_eq!(
            error.to_string(),
            "exporting image: writing 'a.png': access denied"
        );
    }

    #[test]
    fn details_list_every_child_and_fix() {
        let error = Error::with_children(
            "2 nodes are broken",
            vec![
                user_error!("a is wrong").fix("fix a"),
                internal_error!("b exploded"),
            ],
        );
        let details = error.details();
        assert!(details.contains("a is wrong"));
        assert!(details.contains("try: fix a"));
        assert!(details.contains("b exploded"));
        assert!(details.contains("this is a bug"));
    }
}
