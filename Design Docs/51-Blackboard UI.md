# Blackboard UI

*2026-03-22*

## Context

The blackboard panel lets users edit the variables exposed by the current ISF shader (floats, ints, bools, colors, enums, vec2, vec4). Needed re-implementation after the Tauri to Dioxus migration.

## Reactivity: bridging Runtime state with Dioxus

### The problem

The blackboard (variable values) lives in the Runtime behind `Arc<Mutex<Runtime>>`. Dioxus is retained-mode and only re-renders when signals change. We need to bridge these two worlds.

### Alternatives considered

**Signal per variable** — each variable gets its own Signal, updated on user input. No polling, very responsive. But external changes (OSC, automation) wouldn't be reflected, and managing per-variable signals when the node changes is complex.

**Snapshot into signal** — poll runtime in a coroutine, copy all variable data into a `Signal<Vec<VariableSnapshot>>`. Idiomatic Dioxus but duplicates all data between runtime and UI.

**Version counter signal** — a single `Signal<u64>` bumped on user input and node selection. Component reads it (subscribes), then reads runtime directly. No duplication, only re-renders when bumped. But requires remembering to bump at every mutation point.

### Chosen (temporary): Frame ticker

Force re-render every ~16ms via a `use_future` loop that bumps a signal. The component reads directly from the Runtime during render — zero data duplication.

> "okay for a hack for now, we need to deeply rethink the variable systems anyway soon"

This is explicitly temporary. The concern with the version counter approach was that it requires discipline at every mutation point. The concern with the ticker is performance, but with <20 variables the re-render cost is negligible.

## Blitz input limitations

Blitz doesn't support `<input type="range">`, `<input type="color">`, or `<select>`. We use text inputs and clickable divs as workarounds. Revisit when Blitz adds support or when we build custom widgets.

## Future: Runtime-agnostic variable system

The current architecture (Runtime owns the Blackboard) creates friction:
1. Dioxus can't observe changes reactively without hacks
2. MapGyver and Chataigne have their own variable/parameter systems — the Runtime should work with any of them

The planned direction: Runtime accepts a trait/interface for reading variable values instead of owning a concrete `Blackboard`. Each host app plugs in its own variable system.

## Notes for later

- The blackboard reactivity hack should be replaced when the variable system is redesigned
- Color picker currently only edits RGB, no alpha slider
- No drag-based number editing (like ImGui) — just text inputs for now
- Enum uses click-to-cycle; should become a proper dropdown when Blitz supports `<select>`
