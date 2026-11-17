//! What a node, a scene or a function declares it takes and gives - its
//! slots - and the values that travel through them.
//!
//! - The declaration: a [`SlotContract`] is what binds the runtime (its
//!   [`SlotType`], the [`Encodings`] it accepts or produces, its [`Role`], its
//!   [`Domain`]); a function's [`Signature`] lists them. [`plug`] says what
//!   connecting one slot to another takes. See `247-Slot Types.md`.
//! - The values: `Value` (value only), `ValueMetadata`, and
//!   `ValueWithMetadata` (the two paired by construction, impossible to
//!   mismatch), plus the per-type value/metadata structs (`FloatValue` /
//!   `FloatMetadata`, ...).

// So the `EnumValueBridge` derive's emitted `::slots::...` paths resolve inside
// this crate too, not only in the crates that depend on it.
extern crate self as slots;

mod domain;
mod encoding;
mod plug;
pub mod prelude;
mod role;
mod signature;
mod slot_id;
mod slot_type;
mod val_bool;
mod val_color;
mod val_color_gradient;
mod val_date;
mod val_enum;
mod val_event;
mod val_float;
mod val_frame_index;
mod val_image_size;
mod val_int;
mod val_ivec2;
mod val_ivec3;
mod val_ivec4;
mod val_mat3;
mod val_mat4;
mod val_path;
mod val_rich_text;
mod val_string;
mod val_time;
mod val_vec2;
mod val_vec3;
mod val_vec4;
mod value;

pub use domain::*;
pub use encoding::*;
pub use plug::*;
pub use role::*;
pub use signature::*;
pub use slot_id::{OptionId, SlotId};
pub use slot_type::*;
// The `EnumValueBridge` trait and its derive macro, re-exported under the same
// `slots::EnumValueBridge` path (the path the derive's generated impl targets)
// so `#[derive(slots::EnumValueBridge)]` brings both - same trait+derive
// share-a-name pattern as `serde::Serialize`.
pub use slots_derive::EnumValueBridge;
pub use val_enum::EnumValueBridge;
