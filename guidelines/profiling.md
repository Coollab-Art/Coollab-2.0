# Profiling

Scopes say which subsystem is slow; a sampling profiler says which function inside it. Instrument at boundaries, sample for detail (`232-Timing Scopes.md`).

## Timing scopes

- **A scope is a `tracing` span**: `#[tracing::instrument(skip_all)]` on a function (async ones included: the span is entered once per poll, so it times the polls, not the waits), `let _scope = tracing::info_span!("name").entered();` around a block. Never hold an `.entered()` guard across an `.await` (clippy's `await_holding_invalid_type` refuses it), and always `skip_all`: a scope's fields are formatted while a recording keeps a trace, so it names the ones it needs with `fields(..)` (`scripts/check_instrument_skip_all.py`).
- **Two field names mean something to the recorder** (`profiler::ScopeRecorder`): `kind` refines the scope's statistics (`execute: Render Pass`), so it must be a small, stable set of values, never a path or a user's name; `task` (a `u64`) chains the slices of one task in the trace. Every other field only goes to the trace, and is formatted only while a recording keeps one.
- **Where scopes go**: the editor's frame and its phases, `step` / `render` / `execute_value`, each executed op (one scope in `execute_op`, its `kind` the op's), compile phases, instantiation, each task poll and slice (`tasks`' `run_entry`, `kind` the task's `Task::kind`). Add one only where sampling is blind: GPU work, a wait on async work, a handoff between threads, attribution to an op or a node. A scope added during an investigation stays if it names a real unit of work.
- **Off, a scope costs a few nanoseconds**: the log's layers take events only, and the recorder's filter disables every span's call site while no recording lives (`profiler/tests/idle_scope_cost.rs`, a test binary of its own: interest is process-wide, so another test's recording would enable what it measures). So the instrumentation ships in release builds.
- **wgpu's and egui's own scopes** come through the `profiling` crate's `profile-with-tracing` feature, which the editor and the tests app enable.
- **A scope's time is inclusive**: it counts the scopes nested in it. Its statistics are filed under the thread that closed it, by role: a trailing index is dropped, so `tasks-cpu-0` to `tasks-cpu-7` share a row; the trace keeps each thread.
- **Every thread has a name**, which the statistics and the trace show it by: clippy refuses a bare `std::thread::spawn` (`clippy.toml`).

## Recording

- **Each `ScopeRecorder::start` is a recording of its own**, ended by dropping or finishing it, so recordings never end each other's.
- **Editor**: the `profiler.scope_timings` debug window records while it is open. Over MCP, `profiler.start_recording { with_trace }`, then `profiler.read_scope_timings` for the statistics so far, and `profiler.stop_recording` or `profiler.stop_recording_and_write_trace { trace_out }` to end it.
- **Tests app**: `cargo run -p tests -- --group <group> --scope-timings-out scope_timings.json --trace-out trace.json`.
- **The trace** is in the Chrome trace format: ui.perfetto.dev opens it with nothing to install, and it is plain JSON for a script (`"ph": "X"` slices, `"s"`/`"t"`/`"f"` flows per task).

## Benchmark

- **`cargo bench -p tests`** times every test, phase by phase (compile, instantiate, cold first frame, warm first frame, steady frames) in an optimized build; `src/tests/README.md` says what each phase is. `--out FILE` keeps every sample, `--compare FILE` prints the warm and steady frames that changed significantly. Never compare timings from two machines; the report refuses to. Each group's totals can be verified against `src/tests/budgets.toml`: memory by `--memory-only` (in CI), timings by `--verify-budgets` on the machine that recorded them; `--update-budgets` raises one, and the commit message says why.
- **`cargo bench -p editor`** times the editor's own work in a headless `TestEditor`, scenario by scenario (`benchmarking/scenarios.rs`: startup, an idle frame over a 512-node graph, a frame of panning, zooming, dragging a node, typing in the palette and the nodes menu, every debug window open, a slider value, undo and redo of a large paste), with the heap each took and the UI thread's allocations per run. `--scenario TEXT` filters; `--out`, `--compare`, `--memory-only`, `--verify-budgets` and `--update-budgets` work as the tests' do, against `src/apps/editor/budgets.toml`, paths relative to the editor's folder. Headless leaves the window's own costs out (the surface, present, vsync): the `editor.frame_times` window covers them. A gesture or a window that could grow unseen gets a scenario.
- **When a heap budget fails, `--features dhat-heap`** profiles the editor bench's heap by call site into `dhat-heap.json` (open it in DHAT's viewer, `dh_view.html`, or read its JSON): run it on the one scenario (`--scenario`).
- **Benchmarks are built like the shipped binary**: the bench profile and `[profile.profiling]` inherit `release`, and must not differ from it in what affects speed (LTO, codegen units).

## Op profiler and counters

- **`runtime::OpProfiler`**, passed to `Runtime::step` / `render` / `execute_value`, says what became of every op of the pull - `Executed`, `CacheHit` (needed and at hand), `Pending` (loading, not fast), `Failed`, `NotPulled` (nothing asked for it) - per op of each call (`OpCallId`: function, op, call path), with its own CPU time (its calls left out, so samples sum) and its recent median, p95 and max. `None` costs the pull nothing.
- **Per node**: each sample says the node it serves (`OpSample::placed_by`: the outermost placed call on its path), and `PullProfile::cost_by_node` sums them, the plumbing between nodes left out. The editor profiles its preview every frame (`preview_profile.rs`): the `profiler.op_profile` window lists the last frame's ops, `graph.show_performance` badges each node with its typical time and its share of the display's frame, and `profiler.read_preview_costs` answers both over MCP. A pull's GPU time is `Awaiting` until it comes back, `Untimed` when it never will (`PullGpuTime`).
- **GPU time**: a pass begun on the frame (`FrameEncoder::begin_*_pass`) is timed for the op running; a pass outside any op (the fit to the render size) counts in the pull's total only. The times come back a frame or two later, taken in by `Runtime::poll_profiles` or the next profiled pull, never waiting: `OpProfiler::latest_timed` is the last pull they reached. A device without `TIMESTAMP_QUERY` gives CPU times only; a timing failure leaves the pull untimed and waits in `OpProfiler::take_gpu_failure`. A job's work (a decode on a worker) is not in its op's time.
- **`Runtime::counter_snapshot()`** is always on: ops executed, cache hits, texture copies, buffer copies, in-place writes, uploads, readbacks, submits, evictions. Diff two snapshots around a frame (`CounterSnapshot::since`) to assert an optimization happened; `by_op_kind` names the `OperationKind` behind a copy. A new event worth asserting on gets a `Counter` variant and a `FrameEncoder::count` where it happens. A snapshot test asserts them through its variant's `counters` (`guidelines/testing.md`; `--print-counters` shows every frame's), the editor answers them with `runtime.read_counters`.
- **`Tasks::statistics()`** (`tasks.read_statistics` over MCP, and the task monitor's statistics): per task kind (`Task::kind`), how many ended, were cancelled or failed, and the median, p95 and max of their wait for a lane (high: the lane is saturated) and, of the tasks done, their spawn to end, busy time and longest poll. A runtime job hands its failure to the runtime, so its task is never counted as failed.
- **`Runtime::gpu_resource_report()`**: wgpu's own counts (its `counters` feature) of live objects and their bytes, and the allocator's allocated vs reserved bytes where the backend sub-allocates. `Runtime::held_resources()` adds what the cache store holds - by kind of output, its bytes, its free textures and buffers - and names every count (`HeldResources::gauges`).
- **The editor's own frames are always timed** (`frame_times.rs`), phase by phase - before the UI, the Main and Gpu lanes' task slices (by kind, from each poll's `PollOutcome::ran`), the UI, after it, tessellation, paint - over the last 30 seconds: the `editor.frame_times` window and `profiler.read_frame_times` show each phase's median, p95 and max, the interval between frames, and the frames whose work stood out with what ran in them. A new phase of the frame gets a `Phase` of its own rather than hiding in another.
- **What the UI must never cost is an editor test** (`tests/ui_costs.rs`): an idle editor asks for no frame, a node drag or a slider recompiles nothing (`compiles_started`), nodes off screen draw no shape. A new continuous gesture gets its no-recompile test there.
- **The editor samples them every second, all session** (`resource_monitor.rs`), with the process's resident memory (`machine_info::process_resident_bytes`): the `runtime.resources` window draws them now and over the last hour, `runtime.read_resources` answers the latest, and with `log.verbose` the log gets one a minute.

## Leaks and real-time threads

- **A soak** (a test variant's `soak`, in an `_extras_soak` group) runs thousands of frames with variables, render sizes and restarts changing on a script, and fails when anything the runtime holds peaks higher in its second half than in its first (`src/tests/README.md`).
- **A real-time thread never allocates**: the audio callback (`store_samples`) is tested to make no allocation, counted per thread by `benchmark::allocations_on_this_thread`, which the runtime's unit tests install. Code run by a future real-time thread (an output window's) gets the same test.

## GPU captures

- **A capture is RenderDoc's** (or Xcode's, with Metal capture enabled): it holds the API calls, resources and pixels of the frame captured, and what each resource held when it began. wgpu takes one only when the debugger launched the process, and RenderDoc's **only in a debug build** (wgpu-hal loads it under `debug_assertions` alone): `renderdoccmd capture -w <debug exe> <args>`, whose captures land next to the path `-c` gives.
- **Tests app**: `--capture` captures each frame the run compares, not the frames before it nor its readback: `renderdoccmd capture -c <folder>/name -w target/debug/tests.exe --test <name> --capture`, one capture per frame.
- **Editor**: `gpu.capture_frames { frames_from_now, count }` captures the preview's next frames - their step and render, not egui's paint - each in a capture of its own, and answers once they are done, with the ops they ran: a static graph's frames run none, and capture nothing. It is unavailable without a debugger attached.
- **Read it as text**: `renderdoccmd convert -f <capture>.rdc -o capture.xml -c xml` writes every call of the capture as XML, which a script or an agent can read (`vkCmdDraw`, `vkCmdCopyBuffer`, the debug labels naming each pass).
- **In code, a capture is `GpuDevice::start_capture`**, a guard that ends it, the GPU waited for, when dropped: the one `unsafe` wgpu's capture API asks for lives in `runtime/src/gpu/capture.rs`.

## Sampling

- Build with `--profile profiling` (release, with debug symbols, so samples name functions): `cargo build -p tests --profile profiling`.
- Record with [samply](https://github.com/mstange/samply) (`cargo install --locked samply`), **from the binary's folder**: the PDB path the linker writes into the binary is only its file name, which samply resolves against its working directory (`--symbol-dir` doesn't find it). On Windows samply drives xperf, from the Windows Performance Toolkit (a feature of the Windows ADK installer), and asks for administrator rights.
  ```
  cd src/target/profiling
  samply record --save-only --unstable-presymbolicate -o <somewhere>/profile.json.gz -- ./tests.exe --group <group>
  ```
- **Read it as text**: `python scripts/summarize_profile.py <somewhere>/profile.json.gz` prints each thread's top functions by self and by inclusive time (`--thread`, `--top`, `--min-samples`). `samply load <file>` opens the same file in the Firefox Profiler, as a timeline and flame graph.
