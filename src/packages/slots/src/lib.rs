//! What a HirNode, a scene or a function declares it takes and gives - its slots, gathered in an
//! [`Interface`] whose contract half is its [`Signature`] - and the values that travel through
//! them. An input holds its semantics (its contract, its default) apart from how a UI edits it
//! (its [`EditingSpec`]), and whether a wire may feed it ([`Feeding`]). A HirNode's pins carry the
//! same default and editing spec until they switch to slots. An interface may be generic, an
//! input (a Bundle, or any colour) bound to the type wired into it when placed, an output the
//! same as it or two Tables merged ([`BoundTypes`]: what a placement makes of it is one
//! [`Placement`], which the compile and the editor share), and may call a scene on each row of a
//! Table, fed to an input taking a function of its columns ([`row_function_type`]). Whether
//! a slot plugs into another, and through which [`Conversion`], is [`plug()`]'s to answer. See
//! `247-Slot Types.md` and `248-Scenes Declare Slots.md`.

// So the `EnumValueBridge` derive's emitted `::slots::...` paths resolve inside
// this crate too, not only in the crates that depend on it.
extern crate self as slots;

mod arguments;
mod bound_types;
mod contract_encodings;
mod conversion;
mod declared_input;
mod declared_type;
mod dimension;
mod domain;
mod editing_spec;
mod encoding;
mod frame;
mod generics;
mod interface;
mod keyframe_table;
mod library_entry_id;
mod lifting;
mod matching;
mod one_of;
mod placement;
mod plug;
pub mod prelude;
mod produced;
mod region;
mod resolution_scale;
mod role;
mod rows;
mod signature;
mod simulation;
mod slot_id;
mod slot_type;
mod storage;
mod table;
#[cfg(test)]
mod test_support;
mod val_angle;
mod val_bool;
mod val_color;
mod val_date;
mod val_depth;
mod val_direction2d;
mod val_direction3d;
mod val_displacement2d;
mod val_displacement3d;
mod val_duration;
mod val_enum;
mod val_event;
mod val_frequency;
mod val_image_size;
mod val_image_storage;
mod val_int_vector2;
mod val_int_vector3;
mod val_int_vector4;
mod val_integer;
mod val_length;
mod val_matrix3;
mod val_matrix4;
mod val_number;
mod val_opacity;
mod val_path;
mod val_percentage;
mod val_position2d;
mod val_position3d;
mod val_radiance;
mod val_relative_depth;
mod val_rich_text;
mod val_rotation2d;
mod val_rotation3d;
mod val_signed_distance;
mod val_signed_percentage;
mod val_size2d;
mod val_text;
mod val_time_point;
pub use val_time_point::NANOSECONDS_PER_SECOND;
mod val_vector2;
mod val_vector3;
mod val_vector4;
mod value;
mod written_by_dimension;

pub use arguments::*;
pub use bound_types::*;
pub use contract_encodings::*;
pub use conversion::*;
pub use declared_input::*;
pub use declared_type::*;
pub use dimension::*;
pub use domain::*;
pub use editing_spec::*;
pub use encoding::*;
pub use frame::*;
pub use generics::*;
pub use interface::*;
pub use keyframe_table::*;
pub use library_entry_id::*;
pub use lifting::*;
pub use one_of::*;
pub use placement::*;
pub use plug::*;
pub use produced::*;
pub use region::*;
pub use resolution_scale::ResolutionScale;
pub use role::*;
pub use rows::*;
pub use signature::*;
pub use simulation::*;
pub use slot_id::{OptionId, SlotId};
pub use slot_type::*;
pub use storage::*;
pub use table::*;
pub use written_by_dimension::*;
// The `EnumValueBridge` trait and its derive macro, re-exported under the same
// `slots::EnumValueBridge` path (the path the derive's generated impl targets)
// so `#[derive(slots::EnumValueBridge)]` brings both - same trait+derive
// share-a-name pattern as `serde::Serialize`.
pub use slots_derive::EnumValueBridge;
pub use val_enum::EnumValueBridge;
