/// The compiler must surface every error via `Result`; the test suite relies on
/// machine-detectable failures.
pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;
