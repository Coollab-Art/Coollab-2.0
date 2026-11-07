//! The wgpu-decoupled op descriptors the `compiler` builds and the `runtime`
//! executes: the generated flat `RtFunctionDesc`, typed pins, sources, and the
//! `*Desc` types. The editable `IrGraph` and `codegen` (which turns it into an
//! `RtFunctionDesc`) live in the `compiler` crate. These hold no live wgpu
//! handles (the runtime materializes them), and are kept structurally separate
//! from the wgpu execution code elsewhere in `runtime`. See "Desc Pattern" in
//! `AGENTS.md`, `85-IrGraph and OpList.md`, and `92-IR Layer in Compiler.md` (why
//! the IR moved to `compiler`).
//!
//! Operations are grouped by domain into the folders below, mirroring
//! `compiler`'s `ir_nodes` one-for-one (an `DtnX` codegens to an
//! `OpXDesc`). An op is filed by what it *operates on*, not by what it outputs;
//! a domain earns a folder once it has two files, and a lone op stays flat here
//! alongside the cross-cutting foundation shared by every domain. See
//! `131-IrNode and Operation Folders.md`.
//!
//! Most ops have no state beyond their descriptor and so *are* the descriptor -
//! a `pub type OpX = OpXDesc;` alias implementing `Operation`. One that does
//! carry state (a cache, a decoder, a nested `RtFunction`, a parsed form of one
//! of its fields) embeds the descriptor as a field and is built by an `OpX::new`
//! that does the one-time work. See `91-IrNode Unification.md`.

mod audio;
mod file;
mod frame_history;
mod gpu;
mod image;
pub mod input_pin; // Public module rather than a `prelude` re-export, so `InputPin` only enters a scope that asks for it by path - see the type's doc comment
mod interpolation_filter;
mod module;
mod op_switcher;
mod op_video_player;
mod operation_desc;
mod pin;
pub mod prelude;
mod rt_function_desc;
mod shader_type;
mod source;
mod text;
mod typed_value;
mod value;

pub use audio::*;
pub use file::*;
pub use frame_history::*;
pub use gpu::*;
pub use image::*;
pub use interpolation_filter::*;
pub use module::*;
pub use op_switcher::*;
pub use op_video_player::*;
pub use text::*;
pub use value::*;
pub use wgpu; // TODO(RuntimeDesc) we should only expose a few parts (like the texture formats)
