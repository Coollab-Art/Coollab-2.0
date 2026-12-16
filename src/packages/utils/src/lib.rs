//! Workspace-wide low-level helpers. Submodules are flattened (`pub use foo::*`)
//! so callers write `utils::ImageSize`, not `utils::image_size::ImageSize`;
//! `foldwatch` stays namespaced because `Watcher`/`Event` need disambiguation.

mod base36;
mod clamped;
mod code_blocks;
mod debug_option;
mod duration_text;
mod error;
mod file_size_text;
mod float_bits;
mod fractional_order;
// Native only: a browser has no filesystem to watch or list.
#[cfg(not(target_arch = "wasm32"))]
pub mod foldwatch;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
mod hex_id;
mod histogram;
mod image_size;
mod iter;
mod list_edits;
mod math;
mod nanoseconds;
mod path;
#[cfg(not(target_arch = "wasm32"))]
mod process;
mod recent_cache;
mod rect;
#[cfg(not(target_arch = "wasm32"))]
mod running_lock;
mod seeded_random;
mod serde_hash;
mod session_hash;
mod similarity;
mod sorted_vec;
mod string;
mod sync;
mod ui_thread;

pub use base36::*;
pub use clamped::*;
pub use code_blocks::*;
pub use debug_option::*;
pub use duration_text::*;
pub use error::*;
pub use file_size_text::*;
pub use float_bits::*;
pub use fractional_order::*;
#[cfg(not(target_arch = "wasm32"))]
pub use fs::*;
pub use histogram::*;
pub use image_size::*;
pub use iter::*;
pub use list_edits::*;
pub use math::*;
pub use nanoseconds::*;
pub use path::*;
#[cfg(not(target_arch = "wasm32"))]
pub use process::*;
pub use recent_cache::*;
pub use rect::*;
#[cfg(not(target_arch = "wasm32"))]
pub use running_lock::*;
pub use seeded_random::*;
pub use serde_hash::*;
pub use session_hash::*;
pub use similarity::*;
pub use sorted_vec::*;
pub use string::*;
pub use sync::*;
pub use ui_thread::*;

/// [`fs::hash_file`] in a browser, which has no file to read by its path.
#[cfg(target_arch = "wasm32")]
pub fn hash_file(_path: &std::path::Path) -> Result<Option<u64>> {
    Err(desktop_only!("Reading a file by its path"))
}
