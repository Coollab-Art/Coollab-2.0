//! One file per `IrNode` variant - the editable IR struct plus its `impl IrNodeView`
//! (pin shape). The enum, dispatch, `IntoIrNode` wiring, and `IrnGraph` live in
//! the parent `ir` module; each operation's lowered `Op*Desc` + `Operation`
//! executor stay in the `runtime` crate. See `92-IR Layer in Compiler.md`.
//!
//! Nodes are grouped by domain into the folders below, mirroring the `runtime`
//! crate's `operations` one-for-one. A node is filed by what it *operates on*,
//! not by what it outputs. A domain earns a folder once it has two files; a lone
//! node stays here at the root. See `131-IrNode and Operation Folders.md`.

mod audio;
mod frame_history;
mod gpu;
mod image;
mod irn_switcher;
mod irn_video_player;
mod value;

pub use audio::*;
pub use frame_history::*;
pub use gpu::*;
pub use image::*;
pub use irn_switcher::*;
pub use irn_video_player::*;
pub use value::*;
