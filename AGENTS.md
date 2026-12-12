# Coollab

## Project Overview

Coollab is a node-based generative art software. Its goals are to be very easy and intuitive to use, yet very powerful.

V1 had a single node-based UI where each UiNode corresponded to a small bit of shader code, generating one big shader. V2 generalizes this with multiple rendering passes, and also things executing on the CPU (some UiNodes will contain Lua/Python code instead of GLSL).

## IMPORTANT GUIDELINE

This codebase is still being designed, it's the time were we allow ourselves to change everything all the time, in order to converge to the best design possible. DON'T TAKE ANYTHING FOR GRANTED, question everything, don't accept something just because it is how the codebase currently does it. Always try to find the BEST design, NOT the one that takes the least effort and changes the less things. Don't be afraid of big refactors.

**Churn is never a reason.** Never reject, argue against, or even list as a cost, a design because of how much it changes - files touched, signatures, call sites, tests to update. Not in a plan, not in a tradeoff table, not in a post-mortem. Weigh designs only on how good the result is: we are in alpha, much of the code is a prototype, and rewriting it is expected. A past decision whose stated reason was churn is not binding either - when a post-mortem or a comment rejected something "because it would touch every X", re-decide it on merit instead of citing it. What remains a legitimate cost is what stays in the result: an external dependency's API instability, runtime cost, complexity.

**Any plan that makes a design choice starts with `/ideal-design`**: write the end state as if no code existed yet, then justify every way the proposal falls short of it on the result alone. A hook on `ExitPlanMode` refuses a plan without its `## Ideal design` section, or without a line `Ideal design: skipped - <reason>` for a task with only one reasonable shape.

## Getting Started

The instructions for first-time setup of the dev environment are in `GETTING_STARTED.md`.

## Workflow

- **Every conversation ends with the full `/end-session-recap`, run automatically**, after any change but a one-line one (a typo, a constant): every section, never a partial one.
- **A plan's last step is "run `/end-session-recap`", not the individual dispatches.** Noting during planning that some finding will want a vault note or a post-mortem is useful - keep it, as a *hint to the recap*, never as a numbered step to execute inline: written while implementing, those documents predate the work that would change them, and skip the rules of the skills that write them.
- **Write design friction down the moment you hit it**, via `/obsidian-note`, rather than carrying it to the recap. Anything that made the task harder than it should have been counts: a workaround you had to invent, a field doing three jobs, a missing API, a layering smell, a constraint you routed around, a name that misled you. It is evidence for a future redesign, and it is the first thing forgotten once the code finally works - by which point it reads as "how things are" rather than as a problem.
  - Unlike the conclusions the bullet above keeps for the recap, a friction note describes design that already exists, so nothing later in the session can invalidate it.
- Commits use a [gitmoji](https://gitmoji.dev/) prefix. See [docs/Dev/gitmoji.md](docs/Dev/gitmoji.md) for the subset we use.

## Repo layout

- `src/` - Cargo workspace (all apps and packages). **Run cargo commands from here** (i.e. `cd src` *then* `cargo run -p tests`)
- `src-external/` - external code with its own workspaces (forked wgpu, assimp, etc.). Kept separate to avoid workspace conflicts.
- `obsidian-vault/Coollab/` - working notes, TODOs, research, plans, ideas.
- `post-mortems/` - decision logs for hard problems, alternatives considered and why they were rejected, etc.
- `guidelines/` - the coding rules and gotchas. `GENERAL.md` is auto-loaded into context; the other files are on-demand subsystem deep-dives, read the relevant one before working in that area. `guidelines/README.md` says where each kind of fact lives.
- `docs/` - long-form documentation (Coollab values, learning material, technology choices, gitmoji reference). Planned to be moved / merged into other files.
- `communication/` - announcements, open-call submissions, press kits, etc., plus shared communication assets, brand wording, etc. Read `communication/README.md` for the folder layout and reusable templates; use the `/new-submission` skill to start a new submission.
- `website/` - Docusaurus website (coollab-art.com). ALWAYS read `website/README.md` before editing the website, it contains style guidelines, build commands and gotchas.
- `scripts/` - repo-wide scripts that belong to no crate; each one's docstring says what it does. The `check_*` ones are checks, run locally and in CI; the others are tools a dev runs by hand.
- `.github/workflows/` - GitHub Actions: the 3-OS test suite (`test.yml`), the release packages (`release-build.yml`, run by the tag `/release` pushes, packaging files in `src/apps/editor/app-resources/`) and the website deploy. See `guidelines/build-ci.md`.
- `CHANGELOG.md` - what each version changed for users: Highlights, then All changes. `/end-session-recap` adds to its `Unreleased` section, `/release` turns that into a version, and a version's section is the description of its GitHub release.
- `private/` - gitignored. Per-dev personal scraps (your own `wip.md`, etc.). Don't edit other devs' files in here.
- `user-data/` - gitignored. What a debug build of the editor remembers between runs, kept in the checkout so it never reaches an installed Coollab (`directories.rs`).

## Apps and packages

Apps live in `src/apps/`:

- `editor` - main Coollab app (egui/winit). All new UI work goes here.
- `editor-mcp` - the `coollab-mcp` stdio shim that proxies a running editor's MCP tools.
- `editor-dioxus` - **deprecated**, previous proof-of-concept with Dioxus as the UI framework, kept for reference only. It no longer builds: it depends on packages since removed.
- `player` - **planned**. Optimized runtime that renders project files; should be compilable to run in a webpage.
- `launcher` - **planned**. Lets users select their Coollab version and manage their projects.

**Licensing**: the apps, the `tests` app, `coollab-formats` and `coollab-scenes` are GPL-3.0-or-later, every other crate is BSL-1.0 (`LICENSE` at the root has the split, each `Cargo.toml` its `license`). Every crate is `publish = false` until it's actually released on crates.io.

Shared code lives in `src/packages/`. One of them, `egui-noodle` (the node-graph canvas), is a generic crate that knows nothing about Coollab, meant to be published on its own one day. Read its `AGENTS.md` before working in it.

The test suite lives at `src/tests/` - you will use it **a lot**, this is how we develop all our new features; see our TDD workflow and test-authoring rules in [guidelines/testing.md](guidelines/testing.md).

Only create a new package when the code genuinely needs to be reused across multiple apps or packages, or to enforce a layer boundary - mainly for parts we expect to share, or that someone might want without the rest: `compiler` is a pure backend another app can take without the ISF format, and the ISF format without Coollab's own formats. Otherwise it belongs inside the app or package that uses it. One exception: the `utils` crate. A small, generic, domain-agnostic helper (a string/path/math predicate like `is_snake_case`) goes straight into `utils` even when only one caller uses it today - it's low-level and likely to be reused, and `utils` is the obvious place to look for it. Keep code local to the app only when it's specific to that app's domain (test-runner logic, editor widgets, etc.).

## Code Architecture

Each crate's `lib.rs` (`main.rs` for an app without a library) says what it is for; this is the map.

### Three Big Components

1. **UI** (`src/apps/editor`) - **Keep the editor package as thin as possible**: UI code only (widgets, layout, event handlers, view state). Core logic belongs in `compiler`, `runtime`, or a shared package (e.g. `utils`, `slots`, `tasks`), reusable by other apps and testable without a UI. The one exception, the command layer and the project files, is in `guidelines/editor.md`.

2. **Compiler** (`src/packages/compiler`) - app-agnostic and shareable (MapGyver, etc.), decoupled from wgpu details. Its phases have exact names, not interchangeable in code, comments or docs:

   ```
                      |                      compiler                      | runtime
   UiGraph --format--> HirGraph --expand--> IrGraph --codegen--> Executable --instantiate--> Simulation
   ```

   **compile** (`compile_unit`, the only way to an `Executable`: codegen is not exported) is expand, then the passes between (`insert_bakes`, then `insert_conversions`), then codegen, run once per compilation unit - the root, and each gated body, a `DataFunction` its container calls; compilation ends at the `Executable`. A scene placed in a graph is compiled on its own, once per distinct code crossing into it, and linked in by the `HirCall` placing it. A function crosses a call as its code, compiled into the callee, and its captures, ordinary data on the call; a function the callee returns is composed by its caller. Whatever a unit calls - a scene, a gated body - is a `Callee`, which builds its HirNode (a format its scene's graph) for the compiler to compile: every callee is made with the HirNode calling it (`HirNode::callees`), and all of a unit's are built, in parallel, before it expands (`build_callees`), since a call a function crosses expands its callee's graph, and `codegen` is async, building and compiling every callee of the graph in parallel, each in a task, before linking them; `expand` itself compiles no shader. See `compiler/src/lib.rs`.

   The compiler is a pure backend: it takes a `HirGraph` and knows no scene format - the ISF importer is a crate of its own (below), built on its public HirNode vocabulary. `ir` owns the `IrGraph` and its codegen. HirNodes come in three families: `ir::ir_nodes` (the atomics - one per `IrNode` variant, mirroring `runtime`'s `operations`), the per-domain composite modules (`gpu_helpers` for GPU plumbing - `HirFullscreenPass`, `HirMeshPass`, `HirAllInOneComputePass`, `HirInitialColorAttachment`, `HirBake` of a `HirValueFunction` into its ImageData - inserted by `insert_bakes`, one compile pass placing every bake, over the region its readers read (`HirBakeRegion`, each frame); what a composition reads baked it decides where it composes - `Calls::call`, the particle kernels, the texture reads - by one rule, `worth_baking` (a static cost of the function, its reads per point, never where the reader reads finer than the bake's texels), reading the function through a `HirStored` -, ...; `image` for `HirLoadImage`, `HirSquareRenderSize`, `HirImagePixels` (the Table of an ImageData's pixels, read through `HirStored` so an ImageFunction is baked at its resolution); `table` for `HirLoadCsv`, `HirForEachColumn`, and the table operations `HirKeepFirstRows`, `HirSortRows`, `HirFilterRows`, `HirAddColumns`), and the whole-renderer composites in `renderer_3d` and `text` (`HirRenderText`, `HirText`). Only the atomics survive expansion. `shader_interface` joins the two halves: it reflects a `naga::Module`'s declared bindings, vertex attributes, fragment outputs and compute workgroup size and turns them into IrNodes, so a pass composite never hard-codes a binding or an attachment slot; `wgsl_composer` builds the WGSL such a pass takes out of parts written apart, whose names would collide - a part calling earlier parts' functions, one copy per binding and per dimension, a part of a dimension naming the ValueType families (`Position`, `Vector`) as that dimension's types and importing the file of its dimension of a module written once per dimension, and resolving `builtin::`, the compiler's own modules, before any resolver it is given, so nothing shadows them, each added once per shader, `builtin::mix` once per encoding its importers compute, written for it - and `particles` reflects a particle rule - a Brick's outputs playing simulation roles (`slots::SimulationRole`) - (its stages, the fields each reads and writes, bound by role, in the dimension of the system placing it), plans a system of rules and composes its kernels into `HirParticleSystem`, a call stepping its attributes' states - a fixed population's, or a pool's, growing as its spawners give birth - whose particle Table `HirParticleSprites` draws, each particle drawn by the ImageFunction wired into its `sprite`; each step, a system with neighbour rules builds the spatial hash grid they read (`grid.rs`). The graph-authoring vocabulary shared by all of them lives in `hir_graph` (the `HirNode` trait family, `HirGraph`) and `pin`. The values a graph reads from outside its code - an unwired input's, keyed by its authored scene, its UiNode and its slot (`runtime::ValueKey`) - ride on the reads of them (`HirGraph::stored_read`, one per key) and land on each unit's function, so compilation stays inert - a simulation seeds its value store from `executable.stored_reads()` when it is instantiated.

   - **`src/packages/tasks`** - everything that completes later: the scheduler and the registry of tasks. See `guidelines/tasks.md`.
   - **Scene formats** - a *scene* is what the user sees: a black box with inputs and outputs, usable as a UiNode, a layer, a transition picked from a dropdown. Its *format* (an ISF, an image file, Coollab's own graph, a HirNode built in) is the implementation detail behind it, which the user never sees. **A particle rule is a Brick whose outputs play simulation roles** (`force`, `init`, `kill`, ...): a particle scene places it as a rule, calling each output where its step calls that role, and any other scene as a scene, its outputs that are a value function of what a graph knows (a force a vector field) its pins, the others none. Scenes, and rules among them, are *entries*: what a UiNode instantiates, what the library lists and a project holds, with an origin a new version is taken from. Layered bottom to top:
     - **`src/packages/scene-format`** - the contract every format implements (`SceneFormat`: a scene's interface, without compiling it, and its graph - a `HirGraph` the compiler compiles to an `Executable` of its own: a format never compiles; and `FileFormat`, for a format whose entries are files - a scene format or the modules': the extensions of its files and of the files they read, which the library watches, and reading one into a source that knows the files it reads - each located as its holder locates it, `FileOnDisk` or a project's asset - and what the file declares of its entry, `declaration`), and what formats, the library and a project share: `SceneId`, `Scene` (a scene's interface, and its `Callee`, compiled by the first graph placing it and shared by every UiNode placing it, as a `HirCall` - one per `compiler::BoundSlots`: the types its generic inputs are bound to, the scenes fed to its inputs calling one on each row, and specialized by its caller for the code of each function wired into it), `Scenes` (the scenes a graph is built against, which the project derives), `EntryDeclaration` (what a file and the `.clbmeta` sidecar beside it declare of its entry: the id and name its library knows it by, and its `EntryMetadata` - its categories, keywords and description, never part of its version, all a project keeps of it).
     - **`src/packages/scene-formats/`** - one crate per format that defines one: `isf` (a GLSL importer, its GLSL fixes, read rewrite and GL's texture convention - the uv origin, edge and encoding its code reads a function by - in `src/packages/shader-utils` for the Shadertoy importer's rewrite to share; every pass a function of a position, composed into what reads it, a `TARGET` baked at its size and a `PERSISTENT` one a state - but for one with a vertex shader of its own, rendered by a pass; its numbers reading code as a Brick's inputs do, a pass's stages calling stubs, the vertex stage refusing a function of a position, one a WIDTH or HEIGHT reads staying data), `image-file` (an image file as a scene: its ImageData out, and, as its one input, what it is outside its extent), `video-file` (a video file as a scene, at the time it inherits), `table` (a Table as a scene: its schema and a CSV of its rows, the Table out), `coollab` (crate `coollab-formats`: Coollab's own formats - the node graph, `ui_graph`, which the editor feeds a UI-agnostic `UiGraph`, a scene of its own (`GraphScene`) whose Input and Output UiNodes are its interface, so a graph places another, and a function picked for an input, or its default, a hidden UiNode the input's UiNode owns (`ui_graph/owned.rs`) - an image Input UiNode owning the function standing in for its input, which its graph shows on its own -, and the built-in scenes, `built_in`, each a HirNode of `compiler` built against the types its placement binds, which a project names by a stable id, and the Brick files, `brick` (a scene of WGSL code, called like any scene, the functions wired into it spliced into its ValueFunctions, in the dimension of what is wired into it when it names the ValueType families; its outputs playing simulation roles, a rule, read into what `compiler::particles` reflects), and the particle scene, `particle_scene` (`ParticleScene`): a UiGraph whose Rule UiNodes, "Particles from Table" and "Spawn from Table", and the particle scenes packed in it (`PlacedAs::Pack`), inlined, make one `HirParticleSystem`, its renderers drawing it, its outputs implicit; later layers, timelines, mixers). The graph tests skip them, hand-building a `HirGraph` from `compiler`'s HirNodes.
     - **`src/packages/coollab-scenes`** - the library of entries the user can place, scenes - the Bricks playing simulation roles also rules - and of the modules their code imports (`SceneLibrary`: the built-in scenes, the shipped and the user's folders, each library a package - `coollab` and `user`, a third, `builtin`, the compiler's own modules, belonging to no library (`compiler::wgsl_composer`) - and each entry identified by its package and its id there (`slots::LibraryEntryId`, `coollab::Disk`, beside the interface naming one as an input's default function: the id it declares, else its file's name), never by where its file is, two entries of one id both refused, a user's entry listed beside a shipped one of its id, never shadowing it, each entry's metadata merged with its `.clbmeta` sidecar, hot reload; the modules, the `.wgsl` files under a library's `Modules/`, named from there in its package (`coollab::random`) - a folder of `2d.wgsl` and `3d.wgsl` one module written once per dimension (`coollab::dimension`) - `LibraryModules` resolving imports in the importer's dimension; an entry's version including its imported modules', transitively), each entry in it (`LibraryEntry`) holding the source a project copies, of the closed set of formats it knows (`CopySource`): a scene's (`SceneCopySource`: the file formats of scenes Coollab reads, and the built-in one) or a module's. A project's own scenes, and its copies - each storing the copies its imports and default functions resolve to - live in the editor's document.

3. **Runtime** (`src/packages/runtime`) - the environment functions run in: it instantiates an `Executable` into a `Simulation` (the executable loaded, with its state and its clock), owned by the caller that steps it (the one call that changes it, besides `restart` and a fresh simulation taking its state from the one it replaces, `take_state_from`) and renders it (a pure read of it) each frame through the shared `Runtime` (the preview, an export, a test). As simple as possible, "close to the metal": a plain executor, so UI preferences (e.g. device selection) belong to the UI layer, not the Runtime. **All low-level real-time rendering features belong here** (NDI output, GPU readback, etc.).

**`src/packages/control`** (beside them) - MIDI and the virtual controller, giving values its host routes.

### Code is plain data

An op is its own data (`Operation`, one variant per `Op*` struct in `runtime/src/operations/`), run through the `Execute` trait with `&self`: it keeps nothing between runs - what lasts is the simulation's state, reached through the context. A `*Desc` is only the description of a wgpu object an op creates (`BindGroupLayoutDesc`, `VertexBufferLayoutDesc`). **IR-level description types carry no `Desc` suffix** - `shader_interface::BindGroupLayout`, `UboLayout`. See `222-Flat Module.md`.

### Data vs Value vs Encoding

- `Data` (`runtime`) - the union of what flows between ops: a `Value`, or an ImageData, a buffer...
- `Value` (`slots`) - the CPU **authoring** vocabulary a user wires on a pin: 64-bit, with no unsigned integer.
- `Encoding` (`slots`) - what a value's numbers mean: a colour's space and alpha, an angle's unit. Never a width.
- `Format` (`slots`) - how stored numbers sit in memory: width, normalisation, channel order, packing. Stored data is a `Stored`, an (`Encoding`, `Format`) pair `Encoding::admits`; no encoding is ever recovered from a format. A single value narrows to a shader's 32 bits only at the uniform write.

See `162-Value Widths and Shader Types.md`.

@guidelines/GENERAL.md

## Rules for agents

- When editing the Obsidian vault (`obsidian-vault/Coollab/`), follow the conventions of the `/obsidian-note` skill (read `.claude/skills/obsidian-note/SKILL.md` first).
