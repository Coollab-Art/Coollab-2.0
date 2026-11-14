# Snapshot Test Infrastructure

*2026 March 11*

## Context

We need automated snapshot tests that render ISF shaders and compare output images against reference images. Tests should be fast, deterministic, and easy to maintain.

## Key Decisions

### Reference image storage: flat folder vs nested

**Alternatives:**
- **Nested folders** (reference images next to their ISF files in `isf-tests/`): harder to tell which folders are tests vs references; browsing all references at once is inconvenient
- **Flat `refs/` folder** (chosen): all reference PNGs in one place with naming convention `{isf_stem}_test_{idx}_frame_{frame}.png` (Problem: when testing one specific file, it's a been annoying to have to look for the reference images that are far away)

### Default test resolution: 128x96

Chose 128x96 over the initial 300x200. Non-square aspect ratio to catch ratio-related bugs. Small enough for fast rendering and small reference images on disk, while still showing meaningful visual detail. Tests needing higher resolution can override via JSON config.

### Runtime reuse across tests

**Problem:** Creating a new wgpu context per test is very slow.

**Solution:** Create `Runtime` once in `run_all_tests`, pass `&mut runtime` through. Each test case calls `runtime.reset()` which clears variables, caches, and time state, but preserves the wgpu context. The runtime graph and variables are set per test case (after reset) to properly regenerate GPU resources.

`reset(reset_gpu_caches: bool)`:
- In benchmark mode: `reset(true)` clears texture pool and image library for fairness (some tests would reuse existing resources and the first ones wouldn't)
- In normal mode: `reset(false)` keeps GPU caches for speed

### ISF compilation: once per file, graph setup per test case

Compilation (`compile_isf`) runs once per ISF file (not per test case). But `set_runtime_graph()` must be called per test case after `reset()` to regenerate GPU resources. This avoids redundant compilation while ensuring correct resource state.

### Frame advancing for feedback/ping-pong effects

`time_is_paused` must be set to `false` (unpaused) in tests so `advance_one_frame()` properly increments `frame_index`. Without this, ping-pong textures wouldn't update (caused a problem for game_of_life).

### DATE separated from time advancement

DATE had to moved as a regular blackboard variable to allow tests to set it, allowing them to always use the same date and be deterministic.

`update_date()` was extracted as a separate method from `update_time()`. DATE is wall-clock time (always updates), while time/frame_index are simulation time (paused when `time_is_paused` is true). Tests set a fixed DATE for determinism and don't call `update_date()`.

### Known-failing tests

`isf-tests/failing/` folder holds tests that are expected to fail (unsupported features, driver bugs). Skipped by default, included only when explicitly targeted via `--folder` or `--file` flags.

**Should failing tests always run and alert when they pass?** We discussed this: the idea is that when a failing test starts passing (e.g. after a bug fix or feature addition), we'd want to know so we can move it out of `failing/`. However, we decided NOT to do this: it would be annoying when we explicitly run the failing test to see if it now succeeds: we would have to know that SUCCESS means it's still failing which is confusing.

### Benchmark limitation: image loading included in timing

~~In benchmark mode, render time is measured with `Instant::now()` around the `runtime.render()` call. For ISF shaders that use imported images, the first render triggers lazy image loading from disk into GPU memory, biasing the timing for those shaders. We accepted this for now - the bias is consistent and the alternative (preload pass) isn't worth the complexity until the timings become misleading.~~ The benchmark is now `cargo bench -p tests`, which times a cold first frame (loading included, what opening a test costs) apart from warm and steady frames, where loaded files stay in the store; no readback is timed ([234-Tests Benchmark.md](234-Tests%20Benchmark.md)).
