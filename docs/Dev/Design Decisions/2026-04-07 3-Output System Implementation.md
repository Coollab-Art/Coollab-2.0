# Output System Implementation

## Context

Coollab needs configurable outputs: the user adds output windows, fullscreen screens, or (future) NDI streams. Each output independently renders a scene at its own resolution/framerate. The preview reuses an output's texture when one exists, rather than re-rendering.

## Architecture Decision: Editor-thin, Runtime-heavy

Output logic is split between `runtime`/`runtime_desc` (app-agnostic) and the editor (tao/Dioxus-specific).

**In `runtime_desc`** — Pure config types (`OutputConfig`, `OutputKind`, `SizeConstraint`, `FramerateMode`, `WindowOptions`, `MonitorId`, `MonitorInfo`). No wgpu or windowing dependencies.

**In `runtime`** — A single `RenderLoop` module handles both output windows and preview surfaces. `RenderLoopConfig` controls the differences: whether it drives time, stores last_frame, uses a sub-surface viewport, or clears before blitting. This avoids code duplication between the two nearly-identical render loops.

**In the editor** — Thin wrappers for window creation (tao `WindowBuilder`, decorations, fullscreen, drag), event handling (double-click, Escape, drag_window), the Dioxus UI panel (`OutputSettings`), and reconciliation logic (comparing desired configs vs live windows).

**Why this split:** The runtime needs to be reusable across apps (Coollab, MapGyver, Chataigne). Windowing and UI are app-specific, but the render loop (lock runtime, render, blit to surface, present) is universal.

## Time Management

Only one render thread calls `update_variables()` per frame. The first output is the "time driver" (`is_time_driver: true`). Others just call `render()` without advancing time. When no outputs exist, the preview drives time. This is marked as a hack — in the future each output may have its own render graph and variable store.

## Monitor Identification

tao has no stable monitor ID. `MonitorId` stores `name: Option<String>` + `position: (i32, i32)`. Matching uses fallbacks: name+position first, then name only, then position only, then primary monitor. The available monitors list is refreshed in the reconciliation pass and exposed via `AVAILABLE_MONITORS` for the UI.

## Not Yet Implemented

- NDI output (placeholder in UI, `todo!()` in code)
- Custom framerate / AsFastAsPossible (enum variants exist, not wired to present mode yet)
- Size constraints (ForceSize / ForceAspectRatio — config exists, not applied to render size yet)
- Right-click context menu on output windows
- Multiple previews (one per output)
- Suboutputs / "Mimic" (lightweight outputs reusing a parent's texture)
- Display mapping (multiple outputs tiling a big image)
- "Screen" output type (maybe this mode is a bad idea?)
