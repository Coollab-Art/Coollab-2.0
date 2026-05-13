/// Project-wide error type. Use this and `Result<T>` instead of `anyhow::Error`
/// throughout the workspace - the compiler and runtime must surface every
/// error via `Result` so the snapshot test suite can detect them.
pub type Error = Box<dyn std::error::Error>;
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
