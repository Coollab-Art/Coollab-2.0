# Output System

*2026 April 7*

## Context

Coollab needs configurable outputs: the user adds output windows, fullscreen screens, or (future) NDI streams. Each output independently renders a scene at its own resolution/framerate. The preview reuses an output's texture when one exists, rather than re-rendering.

## Architecture Decision: Editor-thin, Runtime-heavy

Output logic is split between `runtime`/`runtime_desc` (app-agnostic) and the editor (tao/Dioxus-specific).

**In `runtime_desc`** - Pure config types (`OutputConfig`, `OutputKind`, `SizeConstraint`, `FramerateMode`, `WindowOptions`, `MonitorId`, `MonitorInfo`). No wgpu or windowing dependencies.

**In `runtime`** - A single `RenderLoop` module handles both output windows and preview surfaces. `RenderLoopConfig` controls the differences: whether it drives time, stores last_frame, uses a sub-surface viewport, or clears before blitting. This avoids code duplication between the two nearly-identical render loops.

**In the editor** - Thin wrappers for window creation (tao `WindowBuilder`, decorations, fullscreen, drag), event handling (double-click, Escape, drag_window), the Dioxus UI panel (`OutputSettings`), and reconciliation logic (comparing desired configs vs live windows).

**Why this split:** The runtime needs to be reusable across apps (Coollab, MapGyver, Chataigne). Windowing and UI are app-specific, but the render loop (lock runtime, render, blit to surface, present) is universal.

