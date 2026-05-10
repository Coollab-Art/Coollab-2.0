/// Compiler error type. Identical shape to `utils::Error` — use this throughout
/// the compiler so callers can `?` freely. The compiler must surface every
/// error via `Result`; the test suite relies on machine-detectable failures.
pub type Error = Box<dyn std::error::Error>;
/// Compiler result alias paired with [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
