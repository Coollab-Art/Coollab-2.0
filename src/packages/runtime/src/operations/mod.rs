//! The code the `compiler` builds and the `runtime` runs: the `Module` and
//! its `Function`s, the `Op*` structs, typed pins, sources. The editable
//! `IrGraph` and `codegen` (which turns it into a `Module`) live in the
//! `compiler` crate. These hold no live wgpu handles - an op creates them
//! when it runs - and are kept structurally separate from the wgpu execution
//! code elsewhere in `runtime`. See "Code is plain data" in `AGENTS.md`,
//! `85-IrGraph and OpList.md`, and `92-IR Layer in Compiler.md` (why the IR
//! moved to `compiler`).
//!
//! Operations are grouped by domain into the folders below, mirroring
//! `compiler`'s `ir_nodes` one-for-one (an `DtnX` codegens to an
//! `OpX`). An op is filed by what it *operates on*, not by what it outputs;
//! a domain earns a folder once it has two files, and a lone op stays flat here
//! alongside the cross-cutting foundation shared by every domain. See
//! `131-IrNode and Operation Folders.md`.
//!
//! An op is plain data, run through `Execute` with `&self`: what it keeps
//! between runs - a decoder's cursor, a state's past values, a call's last
//! outputs - is the simulation's, reached through the context. See
//! `91-IrNode Unification.md` and `222-Flat Module.md`.

mod audio;
mod file;
mod forwarded_roles;
mod function;
mod gpu;
mod image;
pub mod input_pin; // Public module rather than a `prelude` re-export, so `InputPin` only enters a scope that asks for it by path - see the type's doc comment
mod interpolation_filter;
mod module;
mod op_call;
mod op_match_option;
mod op_switcher;
mod op_video_player;
mod operation;
mod particle_shape_pin;
mod pin;
pub mod prelude;
mod state;
mod table;
mod text;
mod typed_value;
mod value;

pub use audio::*;
pub use file::*;
pub use forwarded_roles::*;
pub use gpu::*;
pub use image::*;
pub use interpolation_filter::*;
pub use module::*;
pub use op_call::*;
pub use op_match_option::*;
pub use op_switcher::*;
pub use op_video_player::*;
pub use state::*;
pub use table::*;
pub use text::*;
pub use value::*;
pub use wgpu; // TODO(RuntimeDesc) we should only expose a few parts (like the texture formats)
