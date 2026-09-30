//! Workspace-wide low-level helpers. Submodules are flattened (`pub use foo::*`)
//! so callers write `utils::ImageSize`, not `utils::image_size::ImageSize`;
//! `foldwatch` stays namespaced because `Watcher`/`Event` need disambiguation.

mod base36;
mod debug_option;
mod error;
pub mod foldwatch;
mod fs;
mod image_size;
mod math;
mod path;
mod rect;
mod similarity;
mod string;

pub use base36::*;
pub use debug_option::*;
pub use error::*;
pub use fs::*;
pub use image_size::*;
pub use math::*;
pub use path::*;
pub use rect::*;
pub use similarity::*;
pub use string::*;
