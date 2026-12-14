//! Where the audio the project's scenes hear comes from: the live input, or a file of the project,
//! picked, imported and played.

pub(in crate::command) mod pick_file;
pub(in crate::command) mod set_source;

pub use pick_file::PickFile;
pub use set_source::SetSource;
