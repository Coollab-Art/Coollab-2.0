pub use crate::blackboard::{Blackboard, VariableStore};
pub use crate::var_bool::*;
pub use crate::var_color::*;
pub use crate::var_color_gradient::*;
pub use crate::var_date::*;
pub use crate::var_enum::*;
pub use crate::var_event::*;
pub use crate::var_float::*;
pub use crate::var_frame_index::*;
pub use crate::var_int::*;
pub use crate::var_path::*;
pub use crate::var_string::*;
pub use crate::var_time::*;
pub use crate::var_vec2::*;
pub use crate::var_vec4::*;
pub use crate::variable::*;
pub use crate::variable_id::*;
pub use glam;
// The `EnumVariableBridge` derive macro, re-exported alongside the trait of the
// same name (in `var_enum`) so `use variables::prelude::*` brings both - same
// pattern as `serde::Serialize` the trait + derive.
pub use variables_derive::EnumVariableBridge;
