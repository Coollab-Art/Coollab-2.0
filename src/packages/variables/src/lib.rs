//! Variable types (`VarFloat`, `VarColor`, `VarTime`, ...) and the `Blackboard`
//! that owns them. Each `Variable` carries a `version: u64` so the runtime's
//! per-node caching can detect changes without comparing values. `VariableId`
//! is `"display_name@suffix"` where the suffix is a deterministic FNV-1a hash
//! (see `Post-Mortems/64-Project Save-Load.md` and the "Variable IDs must be
//! deterministic" gotcha in CLAUDE.md). Import via `variables::prelude::*`.

mod blackboard;
pub mod prelude;
mod var_bool;
mod var_color;
mod var_color_gradient;
mod var_date;
mod var_enum;
mod var_event;
mod var_float;
mod var_frame_index;
mod var_int;
mod var_time;
mod var_vec2;
mod var_vec4;
mod variable;
mod variable_id;
