//! Where the audio the project's scenes hear comes from: the live input, or a file of the project,
//! picked, imported and played.

pub(in crate::command) mod add_hashed_file;
pub(in crate::command) mod import_file;
pub(in crate::command) mod pick_file;
pub(in crate::command) mod set_source;

pub use add_hashed_file::AddHashedFile;
pub use import_file::ImportFile;
pub use pick_file::PickFile;
pub use set_source::SetSource;
