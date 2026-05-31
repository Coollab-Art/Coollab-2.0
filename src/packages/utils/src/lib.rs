//! Workspace-wide utilities: `Error`/`Result` types, `ImageSize`, `Rect`, path
//! helpers, string helpers (`is_snake_case`), deterministic hashing
//! (`stable_hash_two_strings`), and the `foldwatch` filesystem watcher.
//! Submodules are flattened (`pub use foo::*`)
//! so callers write `utils::ImageSize`, not `utils::image_size::ImageSize`;
//! `foldwatch` stays namespaced because `Watcher`/`Event` need disambiguation.

mod base36;
mod error;
pub mod foldwatch;
mod fs;
mod image_size;
mod math;
mod path;
mod rect;
mod string;

pub use base36::*;
pub use error::*;
pub use fs::*;
pub use image_size::*;
pub use math::*;
pub use path::*;
pub use rect::*;
pub use string::*;
