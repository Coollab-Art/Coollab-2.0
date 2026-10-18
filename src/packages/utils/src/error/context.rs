//! Growing an error on the way up: what the caller was doing, what the user
//! can try, and turning a `None` into an error.

use super::Error;

/// On a `Result` whose error converts into [`Error`]: say what the caller
/// was doing, propose a fix, or re-classify.
pub trait ResultExt<T> {
    /// Adds the context that becomes the headline.
    fn context(self, context: impl Into<String>) -> Result<T, Error>;
    /// Like [`Self::context`], formatted only on failure.
    fn with_context(self, context: impl FnOnce() -> String) -> Result<T, Error>;
    /// Adds the context and re-classifies the error as a bug in our own
    /// code: see [`Error::internal_context`].
    fn internal_context(self, context: impl Into<String>) -> Result<T, Error>;
    /// Like [`Self::internal_context`], formatted only on failure.
    fn with_internal_context(self, context: impl FnOnce() -> String) -> Result<T, Error>;
    /// Something the user can try.
    fn fix(self, fix: impl Into<String>) -> Result<T, Error>;
}

impl<T, E: Into<Error>> ResultExt<T> for Result<T, E> {
    fn context(self, context: impl Into<String>) -> Result<T, Error> {
        self.map_err(|error| error.into().context(context))
    }

    fn with_context(self, context: impl FnOnce() -> String) -> Result<T, Error> {
        self.map_err(|error| error.into().context(context()))
    }

    fn internal_context(self, context: impl Into<String>) -> Result<T, Error> {
        self.map_err(|error| error.into().internal_context(context))
    }

    fn with_internal_context(self, context: impl FnOnce() -> String) -> Result<T, Error> {
        self.map_err(|error| error.into().internal_context(context()))
    }

    fn fix(self, fix: impl Into<String>) -> Result<T, Error> {
        self.map_err(|error| error.into().fix(fix))
    }
}

/// On an `Option` whose `None` is a failure, not a normal answer: what a
/// library's `None` that does mean failure becomes, so it is never silently
/// ignored.
pub trait OptionExt<T> {
    /// `None` becomes a user error with this message.
    fn context(self, context: impl Into<String>) -> Result<T, Error>;
    /// Like [`Self::context`], formatted only on `None`.
    fn with_context(self, context: impl FnOnce() -> String) -> Result<T, Error>;
    /// `None` becomes a bug in our own code.
    fn internal_context(self, context: impl Into<String>) -> Result<T, Error>;
    /// Like [`Self::internal_context`], formatted only on `None`.
    fn with_internal_context(self, context: impl FnOnce() -> String) -> Result<T, Error>;
}

impl<T> OptionExt<T> for Option<T> {
    fn context(self, context: impl Into<String>) -> Result<T, Error> {
        self.ok_or_else(|| Error::user(context))
    }

    fn with_context(self, context: impl FnOnce() -> String) -> Result<T, Error> {
        self.ok_or_else(|| Error::user(context()))
    }

    fn internal_context(self, context: impl Into<String>) -> Result<T, Error> {
        self.ok_or_else(|| Error::internal(context))
    }

    fn with_internal_context(self, context: impl FnOnce() -> String) -> Result<T, Error> {
        self.ok_or_else(|| Error::internal(context()))
    }
}
