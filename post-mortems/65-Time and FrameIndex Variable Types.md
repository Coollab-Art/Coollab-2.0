# Time and FrameIndex Variable Types

*2026 April 8*

*Superseded by [250-Clock Roles.md](250-Clock%20Roles.md) - describes the old Time and FrameIndex variables.*

## Problem

Time was a global `Variable::Float` at `/Exposed/time` with a separate `Variable::Bool` at `/Exposed/time_is_paused`. FrameIndex was an `InternalVariable`. This had several issues:
- Single global time shared by all ISFs - no per-node time control
- Delta hardcoded to `0.016` (not even 1/60) - no real-time delta or configurable timestep
- No speed control
- f32 time accumulation loses precision after a few hours
- `time_is_paused` was a separate variable instead of metadata on the time variable

## Decisions

### Per-ISF Time and FrameIndex variables

Each ISF that uses `TIME`/`TIMEDELTA` gets its own `Variable::Time`, and each ISF that uses `FRAMEINDEX` gets its own `Variable::FrameIndex`. No more global `/Exposed/time` or `InternalVariableId`.

**Rejected alternative: single global time variable.** Users can't independently control time per node (e.g. pause one effect while another continues).

### i64 nanoseconds for time storage

`TimeData` stores time as `i64` nanoseconds. Conversion to `f32` only happens at the GPU uniform boundary.

**Rejected alternatives:**
- `f32`: loses precision after ~4.5 hours at 60fps - increments become smaller than precision
- `f64`: no precision loss in practice, but integer is cleaner - no rounding errors during accumulation
- `std::time::Duration`: unsigned, can't represent negative time
- `std::time::Instant`: opaque, represents wall-clock points not durations, also can't be negative

i64 nanoseconds gives ~292 years of range, supports negative time, and integer addition has zero rounding error.

### Fixed timestep stores i64 nanoseconds internally

`TimestepMode::Fixed { nanoseconds_per_step: i64 }` - ~~the f32-to-i64 conversion happens once at construction via `TimestepMode::fixed_from_seconds()`~~ superseded: `fixed_from_seconds` is gone, with its only caller - the tests app now leaves its Time variables `Realtime`, advanced by the fixed delta it steps every simulation by (`FRAME_DELTA`), so one value drives a test's clock. A fixed step is written in nanoseconds directly. All subsequent accumulation is integer arithmetic.

### `TimeData` fields are private

`time` and `delta_time` are private. `set_time_in_nanoseconds_i64(new_nanos)` computes `delta_time = new - old` automatically, preventing them from getting out of sync.

### `InternalVariableId` fully removed

Both DeltaTime and FrameIndex are now blackboard variables. `InternalVariables` struct deleted. `ExecutionContext` and `VersionContext` simplified.

### Generic field selector for uniform sources

`UniformSourceDesc::BlackboardVariable { id, field: Option<VariableField> }` - `VariableField::Time(TimeField::Time | TimeField::DeltaTime)` extracts specific fields from compound variables. Extensible to future uses like `VariableField::Date(DateField::Year)`.

**Rejected alternative: `BlackboardVariableDeltaTime { id }` one-off variant.** Not generic, doesn't scale to future field extraction needs.

### Global time speed multiplier

`/Exposed/global_time_speed` is a system Float variable (default 1.0) that multiplies the effective speed of all Time variables. Allows slowing down or speeding up the entire show.

### `has_been_updated` per variable for first-frame skip

Both `TimeData` and `FrameIndexData` have `has_been_updated: bool`. On the first `update_variables()` call, the flag is set to true and the increment is skipped - first frame sees time=0 and frame_index=0 (ISF spec). This replaces the old global `has_rendered` flag on Runtime.

### `on_before_frame()` for scene-switch reset

`RuntimeNode::on_before_frame(&mut self, variables: &mut dyn VariableStore)` is called every frame from `update_variables()` (which has `&mut dyn VariableStore`), propagated through `RuntimeGraph::on_before_frame()`. The Switcher uses it to detect scene changes and reset Time/FrameIndex variables. Controlled by a `reset_time_on_scene_change` Bool variable per Switcher.

### Test determinism

Tests override all Time variables to use `TimestepMode::Fixed` at 1/60s. ~~Date variables use a fixed date with `auto_update = false`.~~ The date is a role parameter the tests driver gives, fixed (`249-Role Parameters.md`). This ensures deterministic output across runs.
