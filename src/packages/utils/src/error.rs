/// Project-wide error type. Use this and `Result<T>` instead of `anyhow::Error`
/// throughout the workspace - the compiler and runtime must surface every
/// error via `Result` so the snapshot test suite can detect them.
///
/// `Send + Sync` so an error can cross threads as it is: a task's result, a
/// command answered from another thread, a `Runtime` on a render thread.
pub type Error = Box<dyn std::error::Error + Send + Sync>;
/// Project-wide `Result` alias paired with [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Return early from the enclosing function with an [`Error`] formatted from
/// the given arguments. Same syntax as `format!`.
///
/// ```ignore
/// if value > MAX {
///     bail!("value {value} exceeds max {MAX}");
/// }
/// ```
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => {
        return ::std::result::Result::Err(format!($($arg)*).into())
    };
}

/// An error that means *our own code* has a bug, as opposed to a problem with
/// the user's input or environment. Carrying that classification in the value
/// (recovered with [`is_internal`]) keeps the degradation path executable, and
/// testable, in debug builds. See `166-Internal Errors.md`.
///
/// Build one with the [`internal!`] macro. Boundaries decide how loud it is: the
/// `tests` app treats it as a hard failure, an app logs or displays it and keeps
/// rendering.
pub struct InternalError {
    message: String,
    backtrace: std::backtrace::Backtrace,
}

impl InternalError {
    pub fn new(message: String) -> Self {
        Self {
            message,
            // Points at the buggy call site. Costs nothing unless
            // `RUST_BACKTRACE` is set.
            backtrace: std::backtrace::Backtrace::capture(),
        }
    }
}

impl std::fmt::Display for InternalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "internal error (this is a bug): {}",
            self.message
        )?;
        if self.backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            write!(formatter, "\n{}", self.backtrace)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for InternalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Same text either way, so a `{:?}` in a test failure stays readable.
        std::fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for InternalError {}

/// Whether this error was built by [`internal!`], i.e. reports a bug in our own
/// code rather than a user or environment problem. Looks through the `source`
/// chain, so an error wrapped to be shared or carried (a task's) keeps its
/// classification.
pub fn is_internal(error: &Error) -> bool {
    is_in_chain::<InternalError>(error)
}

/// Whether `error`, or any error in its `source` chain, is an `E` - how a
/// classification survives being wrapped to be shared or carried.
pub fn is_in_chain<E: std::error::Error + 'static>(error: &Error) -> bool {
    std::iter::successors(
        Some(&**error as &(dyn std::error::Error + 'static)),
        |error| error.source(),
    )
    .any(|error| error.is::<E>())
}

/// Build an [`Error`] reporting a bug in our own code. Same syntax as `format!`.
/// Unlike [`bail!`] this is an expression, so it also works where the error
/// value is built and returned separately.
///
/// ```ignore
/// return Err(internal!("pin '{}' matches no shader entry", pin.name));
/// ```
#[macro_export]
macro_rules! internal {
    ($($arg:tt)*) => {
        $crate::Error::from($crate::InternalError::new(format!($($arg)*)))
    };
}

/// A feature this build can't provide because it runs in a browser (no video
/// decoding, no filesystem, no native libraries, ...). Carrying that in the
/// value (recovered with [`is_unsupported_in_browser`]) lets the app propose
/// the fix, which only it knows (a desktop version to download, or none). See
/// `189-Browser Build Check.md`.
///
/// Build one with the [`unsupported_in_browser!`] macro.
#[derive(Debug)]
pub struct UnsupportedInBrowserError {
    feature: String,
}

impl UnsupportedInBrowserError {
    pub fn new(feature: String) -> Self {
        Self { feature }
    }
}

impl std::fmt::Display for UnsupportedInBrowserError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} is not available in a browser", self.feature)
    }
}

impl std::error::Error for UnsupportedInBrowserError {}

/// Whether this error was built by [`unsupported_in_browser!`], itself or
/// somewhere in its `source` chain.
pub fn is_unsupported_in_browser(error: &Error) -> bool {
    is_in_chain::<UnsupportedInBrowserError>(error)
}

/// Build an [`Error`] saying a feature isn't available in a browser build.
/// Same syntax as `format!`, naming the feature.
///
/// ```ignore
/// return Err(unsupported_in_browser!("Video playback"));
/// ```
#[macro_export]
macro_rules! unsupported_in_browser {
    ($($arg:tt)*) => {
        $crate::Error::from($crate::UnsupportedInBrowserError::new(format!($($arg)*)))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_errors_are_recognized() {
        assert!(is_internal(&internal!("something impossible happened")));
        assert!(!is_internal(&Error::from("a plain user-facing error")));
    }

    #[test]
    fn unsupported_in_browser_errors_are_recognized() {
        assert!(is_unsupported_in_browser(&unsupported_in_browser!("Video")));
        assert!(!is_unsupported_in_browser(&internal!("a bug")));
        assert!(!is_unsupported_in_browser(&Error::from("a plain error")));
    }

    #[test]
    fn internal_error_message_is_preserved() {
        let error = internal!("a {} value reached {}", "Float", "an int field");
        assert!(
            error
                .to_string()
                .contains("a Float value reached an int field")
        );
    }
}
