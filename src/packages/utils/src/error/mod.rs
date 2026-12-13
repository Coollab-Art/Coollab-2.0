//! The project-wide error: one concrete value every crate returns, built
//! with [`user_error!`](crate::user_error!), [`internal_error!`](crate::internal_error!) or [`unsupported_error!`](crate::unsupported_error!) and
//! grown on the way up with [`ResultExt`] / [`OptionExt`]. It carries what a
//! UI needs to show it (a headline, fixes to try, where it happened) and what
//! code needs to branch on it (its [`ErrorKind`], typed attachments found
//! with [`Error::find`]). Cheap to clone, so a task's error reaches every
//! awaiter as it is. See `204-Error Reporting.md` for the design, and
//! `166-Internal Errors.md` for the marker types it replaced.

mod context;
mod format;

pub use context::{OptionExt, ResultExt};
use std::any::Any;
use std::backtrace::Backtrace;
use std::sync::Arc;

/// Project-wide `Result` alias paired with [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Who can act on an error, which decides what a UI offers next to it.
/// Serialized as `user` / `internal` / `unsupported`, which is also how a
/// client reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorKind {
    /// The user's input or environment: they can fix it, so the UI shows the
    /// fixes.
    User,
    /// A bug in our own code: the UI asks to report it.
    Internal,
    /// A feature we don't have yet (an unknown ISF version, an unhandled
    /// file format): the UI asks to request it.
    Unsupported,
}

/// Project-wide error type. A pointer-sized, cloneable handle on the error's
/// data, so a `Result<T>` costs nothing on the happy path and an error is
/// shared between threads and awaiters as it is.
///
/// It does *not* implement `std::error::Error` (a blanket `From<E:
/// std::error::Error>` forbids it); an API that needs one takes
/// [`Error::into_std`], which `?` does on its own.
#[derive(Clone)]
pub struct Error(Arc<Inner>);

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    /// What failed, as the site that built the error saw it.
    message: String,
    /// What the callers were doing, innermost first: each `context` pushes
    /// one. The last is the headline.
    context: Vec<String>,
    /// What the user can try, in the order they were added.
    fixes: Vec<String>,
    /// Facts code branches on, found by type with [`Error::find`].
    attachments: Vec<Arc<dyn Any + Send + Sync>>,
    /// The foreign error this one was converted from, when any.
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    /// Several failures reported as one: each broken part of a compile.
    children: Vec<Error>,
    /// Captured for an internal error, at the site that classified it so.
    /// Costs nothing unless `RUST_BACKTRACE` is set.
    backtrace: Option<Arc<Backtrace>>,
}

impl Error {
    fn new(kind: ErrorKind, message: String) -> Self {
        Self(Arc::new(Inner {
            kind,
            message,
            context: Vec::new(),
            fixes: Vec::new(),
            attachments: Vec::new(),
            source: None,
            children: Vec::new(),
            backtrace: (kind == ErrorKind::Internal).then(|| Arc::new(Backtrace::capture())),
        }))
    }

    /// A problem with the user's input or environment. Prefer the
    /// [`user_error!`](crate::user_error!) macro, which formats.
    pub fn user(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::User, message.into())
    }

    /// A bug in our own code. Prefer the [`internal_error!`](crate::internal_error!) macro.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message.into())
    }

    /// A feature we don't have yet. Prefer the [`unsupported_error!`](crate::unsupported_error!) macro.
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unsupported, message.into())
    }

    /// A foreign error, kept as the `source`. What `?` does; the message is
    /// the foreign one, so the caller adds [`Self::context`] to say what it
    /// was doing.
    pub fn from_std<E: std::error::Error + Send + Sync + 'static>(error: E) -> Self {
        let message = error.to_string();
        let mut this = Self::new(ErrorKind::User, message);
        Arc::make_mut(&mut this.0).source = Some(Arc::new(error));
        this
    }

    /// `errors` as one, with `headline` above them: `None` without any, the
    /// one with it as its context, or [`Self::with_children`].
    pub fn merged(headline: impl Into<String>, mut errors: Vec<Error>) -> Option<Self> {
        match errors.len() {
            0 => None,
            1 => errors.pop().map(|error| error.context(headline)),
            _ => Some(Self::with_children(headline, errors)),
        }
    }

    /// Several failures as one: the headline is `message`, each failure a
    /// child. Internal if any child is, else unsupported if any child is,
    /// else a user error.
    pub fn with_children(message: impl Into<String>, children: Vec<Error>) -> Self {
        let kind = children
            .iter()
            .map(Error::kind)
            .max_by_key(|kind| match kind {
                ErrorKind::User => 0,
                ErrorKind::Unsupported => 1,
                ErrorKind::Internal => 2,
            })
            .unwrap_or(ErrorKind::User);
        let mut this = Self::new(kind, message.into());
        Arc::make_mut(&mut this.0).children = children;
        this
    }

    /// The error as a `std::error::Error`, for an API that wants one. Its
    /// `Display` is this error's; its `source` is the foreign cause, if any.
    pub fn into_std(self) -> Box<dyn std::error::Error + Send + Sync + 'static> {
        Box::new(format::StdError(self))
    }

    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }

    /// What the UI shows first: the outermost context, else the message.
    pub fn headline(&self) -> &str {
        self.0.context.last().unwrap_or(&self.0.message)
    }

    /// The message the site that built the error wrote.
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The contexts added on the way up, outermost first.
    pub fn context_chain(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.0.context.iter().rev().map(String::as_str)
    }

    pub fn fixes(&self) -> &[String] {
        &self.0.fixes
    }

    pub fn children(&self) -> &[Error] {
        &self.0.children
    }

    /// Whether a caller said what it was doing. A user error with no
    /// context and a foreign source shows a bare "Access is denied".
    pub fn has_context(&self) -> bool {
        !self.0.context.is_empty()
    }

    /// The foreign error this was converted from, if it is an `E`.
    pub fn foreign<E: std::error::Error + 'static>(&self) -> Option<&E> {
        self.0
            .source
            .as_deref()
            .and_then(|source| source.downcast_ref::<E>())
    }

    /// The foreign cause, whatever its type.
    pub fn source(&self) -> Option<&(dyn std::error::Error + Send + Sync + 'static)> {
        self.0.source.as_deref()
    }

    /// The first attachment of type `T`, on this error or, depth-first, on a
    /// child. Attachments are kept in the order they were attached, so when
    /// callers up the stack attach `T` again, this is the innermost one:
    /// choose among them with [`Self::find_all`].
    pub fn find<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.find_all::<T>().into_iter().next()
    }

    /// Every attachment of type `T`, depth-first through the children: each
    /// broken part of a compile.
    pub fn find_all<T: Any + Send + Sync>(&self) -> Vec<&T> {
        let mut found = Vec::new();
        self.collect_attachments(&mut found);
        found
    }

    fn collect_attachments<'a, T: Any + Send + Sync>(&'a self, found: &mut Vec<&'a T>) {
        found.extend(
            self.0
                .attachments
                .iter()
                .filter_map(|attachment| attachment.downcast_ref::<T>()),
        );
        for child in &self.0.children {
            child.collect_attachments(found);
        }
    }

    pub fn backtrace(&self) -> Option<&Backtrace> {
        self.0.backtrace.as_deref()
    }

    /// Whether the two would show the same - message, chain, kind and
    /// fixes: what a status re-set every frame with a fresh error compares,
    /// without formatting either. Attachments are not shown, so not compared.
    pub fn same_text(&self, other: &Error) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.message == other.0.message
                && self.0.context == other.0.context
                && self.kind() == other.kind()
                && self.0.fixes == other.0.fixes
                && self.0.children.len() == other.0.children.len()
                && self
                    .0
                    .children
                    .iter()
                    .zip(&other.0.children)
                    .all(|(a, b)| a.same_text(b)))
    }

    /// Whether it is `cause` grown on the way up - its message, its context and its fixes kept,
    /// more added after them - or one of its children is: what tells a failure already shown
    /// from a new one.
    pub fn grew_from(&self, cause: &Error) -> bool {
        let grown = self.0.message == cause.0.message
            && self.0.context.starts_with(&cause.0.context)
            && self.0.fixes.starts_with(&cause.0.fixes);
        grown || (self.0.children.iter()).any(|child| child.grew_from(cause))
    }

    /// Says what the caller was doing: becomes the new headline.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.0).context.push(context.into());
        self
    }

    /// Re-classifies the error as a bug in our own code, with the context
    /// that says why: a missing file is a user error when the user picked
    /// the path, and a bug when it is our bundled resource.
    pub fn internal_context(mut self, context: impl Into<String>) -> Self {
        let inner = Arc::make_mut(&mut self.0);
        inner.context.push(context.into());
        if inner.kind != ErrorKind::Internal {
            inner.kind = ErrorKind::Internal;
            inner.backtrace = Some(Arc::new(Backtrace::capture()));
        }
        self
    }

    /// Something the user can try.
    pub fn fix(mut self, fix: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.0).fixes.push(fix.into());
        self
    }

    /// Replaces the fixes of each error carrying a `T`, itself or, depth-first, a child, by
    /// `fix`: what a caller knowing better than the site that built it offers instead.
    pub fn with_fix_replaced_where_carrying<T: Any + Send + Sync>(
        mut self,
        fix: impl Into<String>,
    ) -> Self {
        let fix = fix.into();
        self.replace_fix_where_carrying::<T>(&fix);
        self
    }

    fn replace_fix_where_carrying<T: Any + Send + Sync>(&mut self, fix: &str) {
        // Leaves shared what it does not change.
        if self.find::<T>().is_none() {
            return;
        }
        let carries = (self.0.attachments.iter()).any(|attachment| attachment.is::<T>());
        let inner = Arc::make_mut(&mut self.0);
        if carries {
            inner.fixes = vec![fix.to_owned()];
        }
        for child in &mut inner.children {
            child.replace_fix_where_carrying::<T>(fix);
        }
    }

    /// A fact code branches on, recovered with [`Self::find`]. Only for a
    /// type some code reads; information goes in the message.
    pub fn attach<T: Any + Send + Sync>(mut self, attachment: T) -> Self {
        Arc::make_mut(&mut self.0)
            .attachments
            .push(Arc::new(attachment));
        self
    }
}

impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        Self::from_std(error)
    }
}

impl From<Error> for Box<dyn std::error::Error + Send + Sync + 'static> {
    fn from(error: Error) -> Self {
        error.into_std()
    }
}

impl From<Error> for Box<dyn std::error::Error + 'static> {
    fn from(error: Error) -> Self {
        error.into_std()
    }
}

/// As its one-line text: what a client reads in a task's record.
impl serde::Serialize for Error {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Build a [`ErrorKind::User`] error. Same syntax as `format!`.
///
/// ```ignore
/// return Err(user_error!("no audio input device named '{name}'").fix("plug one in, or pick another device"));
/// ```
#[macro_export]
macro_rules! user_error {
    ($($arg:tt)*) => {
        $crate::Error::user(format!($($arg)*))
    };
}

/// Build an [`ErrorKind::Internal`] error, a bug in our own code. Same
/// syntax as `format!`.
///
/// ```ignore
/// return Err(internal_error!("pin '{}' matches no shader entry", pin.name));
/// ```
#[macro_export]
macro_rules! internal_error {
    ($($arg:tt)*) => {
        $crate::Error::internal(format!($($arg)*))
    };
}

/// Build an [`ErrorKind::Unsupported`] error, a feature we don't have yet.
/// Same syntax as `format!`.
#[macro_export]
macro_rules! unsupported_error {
    ($($arg:tt)*) => {
        $crate::Error::unsupported(format!($($arg)*))
    };
}

/// What a panic said, from its payload: the `String` or `&str` a `panic!`
/// carries, or a placeholder.
pub fn panic_message(panic: &(dyn Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<String>() {
        return message.clone();
    }
    if let Some(message) = panic.downcast_ref::<&str>() {
        return (*message).to_owned();
    }
    "(no message)".to_owned()
}

/// A feature this build can't provide because it runs in a browser.
/// Carried as an attachment so the app can propose its own fix (a desktop
/// version to download, or none - only the app knows); the kind says whether
/// we could port it ([`unsupported_in_browser!`](crate::unsupported_in_browser!)) or it is impossible in a
/// browser sandbox ([`desktop_only!`](crate::desktop_only!)). See `189-Browser Build Check.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedInBrowser {
    pub feature: String,
}

/// Whether the error, or a child, is a browser limit of either kind.
pub fn is_unsupported_in_browser(error: &Error) -> bool {
    error.find::<UnsupportedInBrowser>().is_some()
}

/// A feature we could build for the browser but haven't: an
/// [`ErrorKind::Unsupported`] error, so the UI asks to request it. Takes the
/// feature's name.
///
/// ```ignore
/// return Err(unsupported_in_browser!("Video playback"));
/// ```
#[macro_export]
macro_rules! unsupported_in_browser {
    ($($arg:tt)*) => {{
        let feature = format!($($arg)*);
        $crate::Error::unsupported(format!("{feature} is not available in a browser yet"))
            .attach($crate::UnsupportedInBrowser { feature })
    }};
}

/// A feature impossible in a browser sandbox (an arbitrary local path, NDI):
/// an [`ErrorKind::User`] error, whose fix the app adds. Takes the feature's
/// name.
#[macro_export]
macro_rules! desktop_only {
    ($($arg:tt)*) => {{
        let feature = format!($($arg)*);
        $crate::Error::user(format!("{feature} is not possible in a browser"))
            .attach($crate::UnsupportedInBrowser { feature })
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Tag(u32);

    #[test]
    fn merged_keeps_a_lone_error_s_fixes_and_nests_several() {
        assert!(Error::merged("headline", Vec::new()).is_none());
        let one = Error::merged("headline", vec![user_error!("a").fix("do this")]).unwrap();
        assert_eq!(one.fixes(), ["do this"]);
        assert!(one.children().is_empty());
        let several =
            Error::merged("headline", vec![user_error!("a"), internal_error!("b")]).unwrap();
        assert_eq!(several.children().len(), 2);
        assert_eq!(several.kind(), ErrorKind::Internal);
    }

    #[test]
    fn kind_and_attachments_survive_context() {
        let error = internal_error!("a bug")
            .attach(Tag(1))
            .context("while doing X");
        assert_eq!(error.kind(), ErrorKind::Internal);
        assert_eq!(error.find::<Tag>(), Some(&Tag(1)));
        assert_eq!(error.headline(), "while doing X");
    }

    #[test]
    fn a_fix_is_replaced_only_where_its_attachment_is() {
        let carrying = user_error!("a")
            .fix("rename it")
            .fix("delete it")
            .attach(Tag(1));
        let other = user_error!("b").fix("keep this");
        let merged = Error::merged("headline", vec![carrying, other])
            .unwrap()
            .with_fix_replaced_where_carrying::<Tag>("update it");
        assert_eq!(merged.children()[0].fixes(), ["update it"]);
        assert_eq!(merged.children()[1].fixes(), ["keep this"]);
    }

    #[test]
    fn internal_context_turns_a_user_error_into_a_bug() {
        let error = user_error!("file missing").internal_context("bundled resource");
        assert_eq!(error.kind(), ErrorKind::Internal);
        assert!(error.backtrace().is_some());
        assert!(user_error!("plain").backtrace().is_none());
    }

    #[test]
    fn find_reaches_a_child() {
        let error = Error::with_children(
            "2 nodes are broken",
            vec![
                user_error!("a").attach(Tag(1)),
                user_error!("b").attach(Tag(2)),
            ],
        );
        assert_eq!(error.find::<Tag>(), Some(&Tag(1)));
        assert_eq!(error.find_all::<Tag>().len(), 2);
        assert_eq!(error.kind(), ErrorKind::User);
        assert_eq!(
            Error::with_children("x", vec![user_error!("a"), internal_error!("b")]).kind(),
            ErrorKind::Internal
        );
    }

    #[test]
    fn same_text_compares_what_is_shown_only() {
        let a = user_error!("x").context("y").fix("z");
        assert!(a.same_text(&user_error!("x").context("y").fix("z").attach(1_u32)));
        assert!(!a.same_text(&user_error!("x").fix("z")));
        // A fix or a kind that changed is a change the user must see.
        assert!(!a.same_text(&user_error!("x").context("y")));
        assert!(!a.same_text(&user_error!("x").context("y").fix("z").internal_context("w")));
        assert!(!a.same_text(&internal_error!("x").context("y").fix("z")));
        assert!(a.same_text(&a.clone()));
    }

    #[test]
    fn an_error_grown_from_another_is_told_from_a_different_one() {
        let cause = user_error!("x").context("y").fix("z");
        let grown = cause.clone().context("w").fix("v");
        assert!(grown.grew_from(&cause));
        assert!(!cause.grew_from(&grown));
        // As one broken part among others.
        let merged = Error::merged("several", vec![user_error!("a"), grown]).unwrap();
        assert!(merged.grew_from(&cause));
        // The same message, from somewhere else.
        assert!(!user_error!("x").context("q").fix("z").grew_from(&cause));
    }

    #[test]
    fn a_foreign_error_is_kept_as_the_source() {
        let error: Error = std::io::Error::new(std::io::ErrorKind::NotFound, "nope").into();
        assert_eq!(
            error.foreign::<std::io::Error>().map(|io| io.kind()),
            Some(std::io::ErrorKind::NotFound)
        );
        assert!(!error.has_context());
        assert!(error.context("reading the settings").has_context());
    }

    #[test]
    fn option_context_makes_an_error_from_none() {
        let none: Option<u32> = None;
        let error = none.context("no default device").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::User);
        assert_eq!(error.headline(), "no default device");
        let error = none.internal_context("a slot was empty").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Internal);
        assert_eq!(Some(3).context("unused").unwrap(), 3);
    }

    #[test]
    fn result_context_wraps_the_error() {
        let result: std::result::Result<(), std::io::Error> =
            Err(std::io::Error::other("disk on fire"));
        let error = result
            .with_context(|| format!("writing {}", "a.png"))
            .unwrap_err();
        assert_eq!(error.headline(), "writing a.png");
        assert!(error.foreign::<std::io::Error>().is_some());
    }

    #[test]
    fn browser_limits_carry_their_attachment_and_differ_in_kind() {
        let porting = unsupported_in_browser!("Video playback");
        assert_eq!(porting.kind(), ErrorKind::Unsupported);
        assert!(is_unsupported_in_browser(&porting));
        let impossible = desktop_only!("NDI output");
        assert_eq!(impossible.kind(), ErrorKind::User);
        assert!(is_unsupported_in_browser(&impossible));
        assert!(!is_unsupported_in_browser(&internal_error!("a bug")));
    }
}
