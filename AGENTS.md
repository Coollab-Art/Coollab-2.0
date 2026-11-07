# Coollab

## Project Overview

Coollab is a node-based generative art software. Its goals are to be very easy and intuitive to use, yet very powerful.

V1 had a single node-based UI where each node corresponded to a small bit of shader code, generating one big shader. V2 generalizes this with multiple rendering passes, and also things executing on the CPU (some nodes will contain Lua/Python code instead of GLSL).

## IMPORTANT GUIDELINE

This codebase is still being designed, it's the time were we allow ourselves to change everything all the time, in order to converge to the best design possible. DON'T TAKE ANYTHING FOR GRANTED, question everything, don't accept something just because it is how the codebase currently does it. Always try to find the BEST design, NOT the one that takes the least effort and changes the less things. Don't be afraid of big refactors.

**Churn is never a reason.** Never reject, argue against, or even list as a cost, a design because of how much it changes - files touched, signatures, call sites, tests to update. Not in a plan, not in a tradeoff table, not in a post-mortem. Weigh designs only on how good the result is: we are in alpha, much of the code is a prototype, and rewriting it is expected. A past decision whose stated reason was churn is not binding either - when a post-mortem or a comment rejected something "because it would touch every X", re-decide it on merit instead of citing it. What remains a legitimate cost is what stays in the result: an external dependency's API instability, runtime cost, complexity.

**Any plan that makes a design choice starts with `/ideal-design`**: write the end state as if no code existed yet, then justify every way the proposal falls short of it on the result alone. A hook on `ExitPlanMode` refuses a plan without its `## Ideal design` section, or without a line `Ideal design: skipped - <reason>` for a task with only one reasonable shape.

## Getting Started

The instructions for first-time setup of the dev environment are in `GETTING_STARTED.md`.

## Workflow

- After implementing a plan, ALWAYS **automatically** run `/end-session-recap` immediately. Most sessions produce something worth capturing - a learning, a gotcha, a post-mortem, a vault note, a TODO cleanup - so the default is to recap. Skip only for trivial work with nothing to dispatch (a one-line typo fix, a rename with no surprises).
- **A plan's last step is "run `/end-session-recap`", not the individual dispatches.** Noting during planning that some finding will want a vault note or a post-mortem is useful - keep it, as a *hint to the recap* ("things already known to belong in the recap"), never as a numbered step to execute inline. Writing those documents while implementing gets them written before the work that would change them, and it bypasses the specialized commands' own rules (`/post-mortem`'s "was this genuinely contested?" bar, `/obsidian-note`'s file-choice conventions), which the recap applies by invoking them properly.
- **Write design friction down the moment you hit it**, via `/obsidian-note`, rather than carrying it to the recap. Anything that made the task harder than it should have been counts: a workaround you had to invent, a field doing three jobs, a missing API, a layering smell, a constraint you routed around, a name that misled you. It is evidence for a future redesign, and it is the first thing forgotten once the code finally works - by which point it reads as "how things are" rather than as a problem.
  - This is a carve-out from the bullet above, not a contradiction of it: that rule keeps *conclusions about the work* until the work is done, because finishing can change them. A friction note describes design that already exists, so nothing later in the session can invalidate it. Go through `/obsidian-note` all the same, so it lands in the right file.
  - File it under the thing that caused the friction, not under what you happened to be building - a `DataGraph` API that fought you belongs with [[Compiler]], even when you met it while writing UI. That is what makes it findable by whoever redesigns that area.
- Commits use a [gitmoji](https://gitmoji.dev/) prefix. See [docs/Dev/gitmoji.md](docs/Dev/gitmoji.md) for the subset we use.

## Repo layout

- `src/` - Cargo workspace (all apps and packages). **Run cargo commands from here** (i.e. `cd src` *then* `cargo run -p tests`)
- `src-external/` - external code with its own workspaces (forked wgpu, assimp, etc.). Kept separate to avoid workspace conflicts.
- `obsidian-vault/Coollab/` - working notes, TODOs, research, plans, ideas.
- `post-mortems/` - decision logs for hard problems, alternatives considered and why they were rejected, etc.
- `guidelines/` - the coding rules and gotchas. `GENERAL.md` is auto-loaded into context; the other files are on-demand subsystem deep-dives, read the relevant one before working in that area.
- `docs/` - long-form documentation (Coollab values, learning material, technology choices, gitmoji reference). Planned to be moved / merged into other files.
- `communication/` - announcements, open-call submissions, press kits, etc., plus shared communication assets, brand wording, etc. Read `communication/README.md` for the folder layout and reusable templates; use the `/new-submission` skill to start a new submission.
- `website/` - Docusaurus website (coollab-art.com). ALWAYS read `website/README.md` before editing the website, it contains style guidelines, build commands and gotchas.
- `scripts/` - repo-wide checks that belong to no crate, runnable locally and from CI (e.g. `check_post_mortem_citations.py`, which verifies every `` `NNN-Title.md` `` citation resolves - they sit in doc comments, so a sweeping identifier rename can sed straight through one and nothing else would notice; `check_command_registry.py`, which verifies every editor command has its entry in `command/registry.rs` and is named like its file, the file being what spells its id; and `check_browser_build.py`, which builds the crates the Player needs for a browser). Also `generate_icons.py`, which regenerates the editor's app icons from the brand masters.
- `.github/workflows/` - GitHub Actions. `deploy-website.yml` ships the website. `test.yml` runs clippy + tests + the snapshot suite on Linux, Windows and macOS, plus the `scripts/` checks and the dependency-license check once (weekly + manual). `release-build.yml` builds the release packages - a Windows zip, a signed and notarized universal macOS app, a Linux tarball and Flatpak bundle. Pushing a `v<version>` tag (matching the editor's `Cargo.toml`, done by `/release`) tests and builds, then drafts a GitHub release with them, to review and publish by hand; a manual run only builds them. It never calls a commit releasable when its 3-OS suite hasn't passed. Their packaging files live in `src/apps/editor/app-resources/`. See `77-CI Tests and Release Builds.md` for the design.
- `CHANGELOG.md` - what each version changed for users: Highlights, then All changes. `/end-session-recap` adds to its `Unreleased` section, `/release` turns that into a version, and a version's section is the description of its GitHub release.
- `private/` - gitignored. Per-dev personal scraps (your own `wip.md`, etc.).
- `user-data/` - gitignored. What a debug build of the editor remembers between runs, kept in the checkout so it never reaches an installed Coollab: `user/` (what follows the person: their settings, the debug options that are on) `machine/` (what stays on this computer: its settings and id, the recent and untitled projects, the log files in `logs/`, one per session) and `library/` (the user's library of scenes). An installed Coollab uses the same folders in the OS's places (`directories.rs`), the library in `Documents/Coollab/Library`.

## Apps and packages

Apps live in `src/apps/`:

- `editor` - main Coollab app (egui/winit). All new UI work goes here.
- `editor-mcp` - stdio MCP shim, built as the binary `coollab-mcp`. A typed `rmcp` proxy of a running editor's `/mcp` tools, which lets the client pick which editor when several run; see `178-Editor HTTP and MCP.md`.
- `editor-dioxus` - **deprecated**, previous proof-of-concept with Dioxus as the UI framework, kept for reference only.
- `player` - **planned**. Optimized runtime that renders project files; should be compilable to run in a webpage.
- `launcher` - **planned**. Lets users select their Coollab version and manage their projects.

**Licensing**: the apps and `compiler-frontend` are GPL-3.0-or-later, every other crate is BSL-1.0 (`LICENSE` at the root has the split, each `Cargo.toml` its `license`). Every crate is `publish = false` until it's actually released on crates.io.

Shared code lives in `src/packages/`. One of them, `egui-noodle` (the node-graph canvas), is a generic crate that knows nothing about Coollab, meant to be published on its own one day. Read its `AGENTS.md` before working in it.

The test suite lives at `src/tests/` - you will use it **a lot**, this is how we develop all our new features; see our TDD workflow and test-authoring rules in [guidelines/testing.md](guidelines/testing.md). Alongside the Rust crate it holds two tools:

- `test-pattern-generator/` - crate that generates the images used by the snapshot tests.
- `isf-reference-compare/` - non-Rust tool that renders our ISF tests through the reference ISF implementation. Reach for it **rarely** - only when we're unsure what official ISF does and reading the VVISF-GL source hasn't settled it; it's an investigation tool, not part of the normal test loop, and the web reference it uses has known bugs. Read its README first.

Only create a new package when the code genuinely needs to be reused across multiple apps or packages. Otherwise it belongs inside the app or package that uses it. One exception: the `utils` crate. A small, generic, domain-agnostic helper (a string/path/math predicate like `is_snake_case`) goes straight into `utils` even when only one caller uses it today - it's low-level and likely to be reused, and `utils` is the obvious place to look for it. Keep code local to the app only when it's specific to that app's domain (test-runner logic, editor widgets, etc.).

## Code Architecture

### Three Big Components

1. **UI** (`src/apps/editor`)
   - Lets users create graphs of nodes, layers, or other interfaces
   - **Keep the editor package as thin as possible** - it should contain UI code only (widgets, layout, event handlers, view state). Core logic belongs in `compiler`, `runtime`, or a shared package (e.g. `utils`, `variables`, `tasks`). This keeps logic reusable across other apps, and testable without spinning up a UI. One deliberate exception: the command layer (`command/`, `document/` - undo history, palette, HTTP/MCP server) and the project files it is saved in (`project/`) live in the editor, because no other app has an undo stack or authors documents - the Player will read the compiled function, not the project - and `Graph` stores egui types anyway; see `177-Command and Edit.md` and `207-Project Document and Sync.md`.

2. **Compiler** (`src/packages/compiler`) - app-agnostic and shareable (MapGyver, etc.), decoupled from wgpu details. Its phases have exact names, not interchangeable in code, comments or docs:

   ```
                       compiler                      |            runtime
   DataGraph --expand--> IrGraph --codegen--> RtFunctionDesc --instantiate--> RtFunction
   ```

   **expand** turns any DataNode into IrNodes in an `IrGraph` (composites become atomics); **codegen** turns one `IrGraph` into an `RtFunctionDesc`; **compile** is the composition (expand -> optimize -> codegen), run once *per compilation unit* - the root plus each gated container - so it produces a tree of descs. **Compilation ends at the desc**: instantiation is the runtime's side of the `Desc` boundary, not a compiler phase. See `85-IrGraph and OpList.md` and `105-Graph as Node and Ir Wrapper.md`.

   Frontend and backend are *phases inside this crate*, not separate crates - `isf`/`shadertoy`/`glsl` parse foreign shader formats into nodes, `ir` owns the `IrGraph` and its codegen. Nodes come in three families: `ir::ir_nodes` (the atomics - one per `IrNode` variant, mirroring `runtime`'s `operations`), the per-domain composite modules (`gpu_helpers` for GPU plumbing - `DtnFullscreenPass`, `DtnMeshPass`, `DtnAllInOneComputePass`, `DtnInitialColorAttachment`, ...; `image` for `DtnLoadImage`, `DtnSquareRenderSize`), and the whole-renderer / shader-importer composites in `renderer_3d`, `text` (`DtnRenderText`, `DtnText`), `isf` and `shadertoy`. Only the atomics survive expansion. `shader_interface` joins the two halves: it reflects a `naga::Module`'s declared bindings, vertex attributes, fragment outputs and compute workgroup size and turns them into IR nodes, so a pass composite never hard-codes a binding or an attachment slot. The graph-authoring vocabulary shared by all of them lives in `data_graph` (the `DataNode` trait family, `DataGraph`) and `pin`. Blackboard variables ride on the `DtnVariable` nodes that read them and land on each unit's desc, so compilation stays inert - nothing activates until the app seeds a store from `desc.all_variables()`.

   - **`src/packages/tasks`** - everything that completes later: a scheduler (an executor on `async-task` with four lanes - Main, Gpu, Cpu, Blocking - families instead of priorities, deadlines, coalescing triggers) and a registry the `tasks.*` commands and the `tasks.monitor` debug window read. The editor polls its Main and Gpu lanes each frame (handing them the `EditorState` and the `Runtime`); its consumers are the preview's compile, every command's late answer, the image export job and the screenshots, the file picker, the export dialog's file-exists check, the node-file watcher, the debug options' save, sending a bug report or feedback, and quitting. Domain-agnostic, builds for the browser. See `192-Task System.md` and `guidelines/tasks.md`.
   - **`src/packages/compiler-frontend`** - the Coollab-specific frontend: turns the state the user authored in the UI (node library, node graphs, layers, switchers) into a `DataGraph` for `compiler` to compile. Deliberately thin - anything an app other than Coollab would want belongs in `compiler`. Today it holds the node library (`scene_library`), an ISF with every file it reads (`isf_source`), the translation of an authored graph into a `DataGraph` (`ui_graph`, which the editor feeds a UI-agnostic `UiGraph`), and the disabled layer stack. The graph tests skip it entirely, hand-building a `DataGraph` from `compiler`'s nodes.

3. **Runtime** (`src/packages/runtime`)
   - Creates GPU objects, opens webcams, creates Python interpreter, etc.
   - Runs the `RtFunctionDesc` the backend produces by instantiating it into a live `RtFunction` (operations executed in topological order, plus a source pool resolved on reference)
   - Should be as simple as possible, "close to the metal"
   - Is a simple executor - UI preferences (e.g. device selection) belong to the UI layer, not the Runtime
   - **All low-level real-time rendering features belong here** (NDI output, GPU readback, etc.)

### Desc Pattern

`*Desc` means exactly one thing: **the not-yet-instantiated form of a runtime (`Rt`) object**. The whole family lives in `runtime/src/operations/` and is reachable from `RtFunctionDesc` (the `OperationDesc` enum, one `Op*Desc` per operation, plus support types like `BindGroupEntryDesc`); the Compiler produces them without coupling to wgpu, and the Runtime instantiates them (`BindGroupDesc` -> `BindGroup`). **IR-level description types carry no `Desc` suffix** - `ir::BindGroupLayout`, `UboLayout`.

### Data vs Value vs ShaderType

Three distinct terms. `Data`, `DataType` and `ShaderType` live in `runtime`; `Value` lives in the `values` package:

- `Data` is the node-flow union (`Value` + images/buffers). See `85-IrGraph and OpList.md`.
- `Value` is the CPU **authoring** vocabulary (float, bool, string, ...) - what a user wires on a pin. It is **64-bit** (`Float` is f64, `Int` is i64) and has no unsigned integer: one signed `Int` covers both. `DataType` is its type-level view.
- `ShaderType` is the **representation** vocabulary - the 32-bit `float`/`int`/`uint`/`vec*`/`mat*` a shader declares a uniform field to be, reflected off the shader itself. `ShaderType::authoring_data_type()` says which `DataType` feeds it (many-to-one: `int` and `uint` both take `Int`), and `write_ubo_bytes` is the single place the narrowing happens.

See `162-Value Widths and Shader Types.md`.

@guidelines/GENERAL.md

## Rules for agents

- When editing the Obsidian vault (`obsidian-vault/Coollab/`), follow the conventions of the `/obsidian-note` skill (read `.claude/skills/obsidian-note/SKILL.md` first).
- `private/` is gitignored and is where each dev keeps their own personal scraps (e.g. `wip.md`). Don't edit other devs' files in here.
