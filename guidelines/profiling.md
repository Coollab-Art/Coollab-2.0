# Profiling

Scopes say which subsystem is slow; a sampling profiler says which function inside it. Instrument at boundaries, sample for detail.

## Timing scopes

- **A scope is a `tracing` span**: `#[tracing::instrument(skip_all)]` on a function (async ones included: the span is entered once per poll, so it times the polls, not the waits), `let _scope = tracing::info_span!("name").entered();` around a block. Never hold an `.entered()` guard across an `.await`.
- **Two field names mean something to the recorder** (`benchmark::ScopeRecorder`): `kind` refines the scope's statistics (`execute: Render Pass`), so it must be a small, stable set of values, never a path or a user's name; `task` (a `u64`) chains the slices of one task in the trace. Every other field only goes to the trace, and is evaluated only while recording.
- **Where scopes go**: the editor's frame and its phases, `step` / `render` / `execute_value`, each executed op (one scope in `execute_op`, its `kind` the op's), compile phases, instantiation, each task poll and slice (`tasks`' `run_entry`, `kind` the task's type). Add one only where sampling is blind: GPU work, a wait on async work, a handoff between threads, attribution to an op or a node. A scope added during an investigation stays if it names a real unit of work.
- **Off, a scope costs a few nanoseconds**: the log's layers take events only, and the recorder's filter disables every span's call site until a recording starts (`a_scope_costs_next_to_nothing_while_nothing_records`). So the instrumentation ships in release builds.
- **wgpu's and egui's own scopes** come through the `profiling` crate's `profile-with-tracing` feature, which the editor and the tests app enable.
- **A scope's time is inclusive**: it counts the scopes nested in it.

## Recording

- **Editor**: the `profiler.scopes` debug window records while it is open; `profiler.start_recording { with_trace }`, `profiler.scopes` (the statistics so far) and `profiler.stop_recording { trace_out }` do the same over MCP.
- **Tests app**: `cargo run -p tests -- --group <group> --profile-scopes scopes.json --trace-out trace.json`.
- **The trace** is in the Chrome trace format: ui.perfetto.dev opens it with nothing to install, and it is plain JSON for a script (`"ph": "X"` slices, `"s"`/`"t"`/`"f"` flows per task).

## Sampling

- Build with `--profile profiling` (release, with debug symbols, so samples name functions): `cargo build -p tests --profile profiling`.
- Record with [samply](https://github.com/mstange/samply). On Windows it records through ETW, which needs an elevated terminal.
