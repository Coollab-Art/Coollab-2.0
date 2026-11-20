# Scene Compiles as Tasks

*2026 November 11*

A scene compiled on its first `place()`, inside the editor's `PreviewCompile`, one synchronous chunk on one Cpu worker: opening a project, or a relink invalidating several scenes, waited for the sum of every scene's compile, and an ISF ran its passes' GLSL -> naga compiles one after the other, each on an 8 MB thread `glsl_to_naga_module` spawned and joined at once. Now ~~`build_data_graph` starts a `CompileScene` task for every scene it reaches~~ the compiler starts a task for every scene a graph calls (`231-Callees Compiled by the Compiler.md`), an ISF compiles each pass on a `task.cpu(..)` slice of its scene's task, and the scheduler's workers carry the stack naga needs.

## Alternatives considered

**Compile units as tasks, vs a batch of big-stack threads per ISF.** The thread batch (`std::thread::scope` in `glsl-utils`, one thread per pass) would have kept the format crates synchronous. Rejected: it starts one thread per pass however many cores the machine has, on top of whatever else runs, and it is a thread outside the scheduler, which `192-Task System.md` rules out. The scheduler bounds every compile's parallelism by its worker count, on any machine. An argument from the user's own machine's core count was dropped when planning - "we shouldn't design Coollab based on the specs of my personal machine". Rejected too: the editor spawning scene tasks while the format crates stay synchronous - an ISF's passes would stay serial, or need that batch anyway. So ~~`SceneFormat::compile`~~ `SceneFormat::build_graph` (`258-Scenes Hand Out a Graph.md`) is async and takes the `TaskContext`.

**The workers have naga's stack, vs a thread per compile, vs a linker flag.** naga's GLSL frontend recurses deeply and needs 8 MB. `tasks::Config::worker_stack_size` is set by each app from `glsl_utils::NAGA_STACK_SIZE`, and `glsl_to_naga_module` runs on the calling thread, its doc stating the stack it needs. Keeping its own thread would have made every slice spawn and join a thread, the cost the slices exist to avoid. A linker flag only sizes the main thread (`189-Browser Build Check.md`), so it stays wasm-only. Cargo's test threads, which call the frontend directly in unit tests, get the stack from `[env] RUST_MIN_STACK` in `src/.cargo/config.toml`.

**`WhenUnwanted::Continue` on `CompileScene`.** Questioned when planning ("why?"), and kept: a build superseded mid-compile (the user edited again) has started compiles the next build will need as well, since the scenes did not change. Cancelling them would throw away work the next build restarts at once; continuing fills the cell the next build reads. A compile that was cancelled anyway (on quit) is not cached, so a later build compiles it again.

**Dedup keyed by the scene's id and source hash.** Two builds asking for one scene while it compiles share one compile (`compile_scene/{id}/{source_hash}`); a finished result stays in the scene's `OnceLock`, since `Dedup` only merges work in flight. That needs an identity on the scene, so `CallableScene` stores its `SceneId`. Rejected: `compile(&self, id, task)`, with every caller passing an id it could get wrong. The awaiter fills its own cell too, so if a join ever matched two cells with one key, both end filled.

**Start every scene, then await in order, vs a join.** ~~`CallableScene::compile` spawns at once and returns a future that only awaits; `build_data_graph` starts every distinct scene `upstream_of_root` reaches, in dependency order, then awaits them all, then places the nodes as before.~~ `Callee::start` spawns at once and returns a future that only awaits; `codegen` starts every callee of the graph, then awaits them all, then links them (`231-Callees Compiled by the Compiler.md`). The `tasks` crate has no join of several handles, and this shape needs none. ~~`place` stays synchronous and reads the filled cell, so a failing scene is still reported at its node, in dependency order, as before.~~ `place` needs no compile at all; a failing scene is reported at the node placing it when its call links.

**One `Tasks::run_and_wait`, vs a test task per crate.** The tests of `isf`, `scene-format`, `coollab-formats` and the editor, and the tests app, all need to run async work from outside any lane. One helper in `tasks` (native only) runs it as a Cpu task and blocks; it passes the output through a channel, since a `TaskHandle` is a future only for a `Clone` output.

~~**`add_isf_nodes` keeps a synchronous path.** `DtnSideBySide` generates an ISF and compiles it inside `expand`, which is synchronous, so the ISF compile is split into `prepare_isf_nodes` and `PreparedIsf::finish`, with `add_isf_nodes` (sync) and `add_isf_nodes_in_slices` (one slice per shader compile, awaited fragment-first in pass order) on top.~~ `DtnSideBySide` became a call, so only the slice compile remains (`231-Callees Compiled by the Compiler.md`).

## Measurements

Debug builds, three runs each, noisy. The ISF tests with the most passes, build + expand + codegen (`--benchmark`):

| Test | Passes | Before | After |
|---|---|---|---|
| multi_scale_bloom | 14 | 1331-1458 ms | 632-727 ms |
| multi_pass_gaussian_blur | 11 | 1098-1507 ms | 487-518 ms |
| time_glitch_rgb | 10 | 774-835 ms | 331-404 ms |
| bloom | 7 | 582-1118 ms | 224-288 ms |

A chain of 14 shipped library scenes, all compiled for the first time, timed through `build_data_graph` and `compiler::compile`: 2.17-3.26 s before, 0.66-0.78 s after; the graph compile alone stays around 0.6 ms. The scene tasks gain as much as the pass slices. ~~In the editor, `PreviewCompile::run` logs the same split under `log.verbose`.~~ The editor times the same split with timing scopes (`232-Timing Scopes.md`).
