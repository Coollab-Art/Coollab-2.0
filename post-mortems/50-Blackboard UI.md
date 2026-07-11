# Blackboard UI

*2026 March 22*

*Superseded - the Dioxus retained-mode reactivity described here was abandoned along with the Dioxus/Blitz editor in favor of the egui `editor` app (see [46-UI Framework Evaluation.md](46-UI%20Framework%20Evaluation.md) for the framework evaluation).*

## Context

The blackboard panel lets users edit the variables exposed by the current ISF shader (floats, ints, bools, colors, enums, vec2, vec4). Needed re-implementation after the Tauri to Dioxus migration.

## Reactivity: bridging Runtime state with Dioxus

### The problem

The blackboard (variable values) lives in the Runtime behind `Arc<Mutex<Runtime>>`. Dioxus is retained-mode and only re-renders when signals change. We need to bridge these two worlds.

### Alternatives considered

**Signal per variable** - each variable gets its own Signal, updated on user input. No polling, very responsive. But external changes (OSC, automation) wouldn't be reflected, and managing per-variable signals when the node changes is complex.

**Snapshot into signal** - poll runtime in a coroutine, copy all variable data into a `Signal<Vec<VariableSnapshot>>`. Idiomatic Dioxus but duplicates all data between runtime and UI.

**Version counter signal** - a single `Signal<u64>` bumped on user input and node selection. Component reads it (subscribes), then reads runtime directly. No duplication, only re-renders when bumped. But requires remembering to bump at every mutation point.

### Chosen (temporary): Frame ticker

Force re-render every ~16ms via a `use_future` loop that bumps a signal. The component reads directly from the Runtime during render - zero data duplication.

> "okay for a hack for now, we need to deeply rethink the variable systems anyway soon"

This is explicitly temporary. The concern with the version counter approach was that it requires discipline at every mutation point. The concern with the ticker is performance, but with <20 variables the re-render cost is negligible.

