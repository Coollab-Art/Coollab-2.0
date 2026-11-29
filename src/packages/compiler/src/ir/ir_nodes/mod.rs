//! One file per `IrNode` variant - the editable IR struct plus its `impl HirNode`
//! (pin shape). The enum, dispatch, `IntoIrNode` wiring, and `IrGraph` live in
//! the parent `ir` module; each HirNode's `Op*` struct and its `Operation`
//! variant stay in the `runtime` crate. See `92-IR Layer in Compiler.md`.
//!
//! These HirNodes are grouped by domain into the folders below, mirroring the
//! `runtime` crate's `operations` one-for-one - except `bundle` and
//! `value_function`, whose HirNodes lower to no operation. A HirNode is filed by what it *operates
//! on*, not by what it outputs. A domain earns a folder once it has two files;
//! a lone HirNode stays here at the root. See `131-IrNode and Operation Folders.md`.

mod audio;
mod bundle;
mod file;
mod gpu;
mod hir_call;
mod hir_match_option;
mod hir_switcher;
mod hir_video_player;
mod image;
mod state;
mod table;
mod text;
mod value;
mod value_function;

pub use audio::*;
pub use bundle::*;
pub use file::*;
pub use gpu::*;
pub use hir_call::*;
pub use hir_match_option::*;
pub use hir_switcher::*;
pub use hir_video_player::*;
pub use image::*;
pub use state::*;
pub use table::*;
pub use text::*;
pub use value::*;
pub use value_function::*;
