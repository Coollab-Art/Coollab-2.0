//! One file per `IrNode` variant - the editable IR struct plus its `impl DataNode`
//! (pin shape). The enum, dispatch, `IntoIrNode` wiring, and `IrGraph` live in
//! the parent `ir` module; each DataNode's `Op*` struct and its `Operation`
//! variant stay in the `runtime` crate. See `92-IR Layer in Compiler.md`.
//!
//! These DataNodes are grouped by domain into the folders below, mirroring the
//! `runtime` crate's `operations` one-for-one - except `bundle`, whose
//! DataNodes lower to no operation. A DataNode is filed by what it *operates
//! on*, not by what it outputs. A domain earns a folder once it has two files;
//! a lone DataNode stays here at the root. See `131-IrNode and Operation Folders.md`.

mod audio;
mod bundle;
mod dtn_call;
mod dtn_match_option;
mod dtn_switcher;
mod dtn_video_player;
mod file;
mod gpu;
mod image;
mod state;
mod table;
mod text;
mod value;

pub use audio::*;
pub use bundle::*;
pub use dtn_call::*;
pub use dtn_match_option::*;
pub use dtn_switcher::*;
pub use dtn_video_player::*;
pub use file::*;
pub use gpu::*;
pub use image::*;
pub use state::*;
pub use table::*;
pub use text::*;
pub use value::*;
