//! CPU value vocabulary: `Value` (value only), `ValueMetadata`, and
//! `ValueWithMetadata` (the two paired by construction, impossible to
//! mismatch), plus the per-type value/metadata structs (`FloatValue` /
//! `FloatMetadata`, ...).

// So the `EnumValueBridge` derive's emitted `::slots::...` paths resolve inside
// this crate too, not only in the crates that depend on it.
extern crate self as slots;

pub mod prelude;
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
mod slot_id;

// The `EnumValueBridge` trait and its derive macro, re-exported under the same
// `slots::EnumValueBridge` path (the path the derive's generated impl targets)
// so `#[derive(slots::EnumValueBridge)]` brings both - same trait+derive
// share-a-name pattern as `serde::Serialize`.
pub use val_enum::EnumValueBridge;
pub use slots_derive::EnumValueBridge;
pub use slot_id::{OptionId, SlotId};
