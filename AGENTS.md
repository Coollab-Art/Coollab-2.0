# Coollab

## Project Overview

Coollab is a node-based generative art software. Its goals are to be very easy and intuitive to use, yet very powerful.

V1 had a single node-based UI where each node corresponded to a small bit of shader code, generating one big shader. V2 generalizes this with multiple rendering passes, and also things executing on the CPU (some nodes will contain Lua/Python code instead of GLSL).

## Repo layout

- `src/` - Cargo workspace (all apps and packages). Run cargo commands from here, or from the repo root with `--manifest-path src/Cargo.toml`.
- `src-external/` - external code with its own workspaces (forked wgpu, egui-snarl). Kept separate to avoid workspace conflicts.
- `website/` - Docusaurus website (coollab-art.com). Deployed to Cloudflare Pages via `.github/workflows/deploy-website.yml`. ALWAYS read `website/README.md` before editing the website, it contains style guidelines, build commands and gotchas.
- `.github/workflows/` - GitHub Actions. `deploy-website.yml` ships the website. `test.yml` runs clippy + tests + the snapshot suite (weekly + manual). `release-build.yml` builds cross-platform executables (manual trigger). See `post-mortems/77-CI Tests and Release Builds.md` for the design.
- `post-mortems/` - decision logs for hard problems; the gotchas below link into them.
- `obsidian-vault/Coollab/` - working notes, TODOs, research, plans, ideas. Read freely for context.
- `communication/` - discrete pieces of communication work (submissions, announcements, press kits), plus shared communication assets.
- `docs/` - long-form documentation (Coollab values, learning material, technology choices, gitmoji reference). Planned to be moved / merged into other files.
- `private/` - gitignored. Per-dev personal scraps (your own `wip.md`, etc.).

## Apps and packages

Apps live in `src/apps/`:

- `editor` - main Coollab app (egui/winit). All new UI work goes here.
- `editor-dioxus` - **deprecated**, kept for reference only.
- `playground` - local-only setup for trying things without rebuilding the main app. Don't commit changes here.
- `tests` - automated test suite.
- `test-pattern-generator` - manual-only utility that draws the snapshot tests' input PNGs into `tests/test-images/`. Own crate so its font + `ab_glyph` dep don't clutter `tests`.
- `player` - **planned**. Optimized runtime that renders project files; should be compilable to run in a webpage.
- `launcher` - **planned**. Lets users select their Coollab version and manage their projects.

Shared code lives in `src/packages/`. Every app and package must be declared as a workspace member in `src/Cargo.toml`. (`values_derive` is the proc-macro crate backing `#[derive(EnumValueBridge)]`; proc macros must live in their own `proc-macro = true` crate.)

The CPU value vocabulary (`Value`, `ValueWithMetadata`, the per-type `FloatValue`/`FloatMetadata`, ...) lives in the low `values` crate; `variables` holds blackboard identity (`VariableId`, `Blackboard`, `NamedVariable`) and depends on `values`. Keep the `Data` vs `Value` distinction: `Data` (in `runtime`) is the node-flow union (`Value` + images/buffers); `Value` is the CPU value vocabulary. See `85-IrGraph and OpList.md`.

Only create a new package when the code genuinely needs to be reused across multiple apps. Otherwise it belongs inside the app or package that uses it.

This gate is about creating new packages, not about adding to the existing shared `utils` crate. A small, generic, domain-agnostic helper (a string/path/math predicate like `is_snake_case`) goes straight into `utils` even when only one caller uses it today - it's low-level and likely to be reused, and `utils` is the obvious place to look for it. Keep code local to the app only when it's specific to that app's domain (test-runner logic, editor widgets, etc.).

## Commit messages

Commits use a [gitmoji](https://gitmoji.dev/) prefix. See [docs/Dev/gitmoji.md](docs/Dev/gitmoji.md) for the subset we use.

## Code Architecture

### Three Big Components

1. **UI** (`src/apps/editor`)
   - Lets users create graphs of nodes, layers, or other interfaces
   - **`editor` (egui/winit) is the active UI package.** `editor-dioxus` is **deprecated** - kept around for reference only. New UI work goes in `editor`; do not add features to `editor-dioxus`
   - **Keep the editor package as thin as possible** - it should contain UI code only (widgets, layout, event handlers, view state). Core logic belongs in `compiler`, `runtime`, or a shared package (e.g. `utils`, `variables`). This keeps logic reusable across other apps (MapGyver, Chataigne, future tools) and testable without spinning up a UI

2. **Compiler** (`src/packages/compiler`)
   - Takes the user-created representation and generates a simplified `RuntimeGraphDesc`
   - Does all the heavy-lifting: converting high-level user representations into simple Runtime operations (loading an image, opening a webcam, doing a GPU draw call, etc.)
   - Decoupled from wgpu details

3. **Runtime** (`src/packages/runtime`)
   - Creates GPU objects, opens webcams, creates Python interpreter, etc.
   - Runs the RuntimeGraph created from RuntimeGraphDesc
   - Should be as simple as possible, "close to the metal"
   - Is a simple executor - UI preferences (e.g. device selection) belong to the UI layer, not the Runtime
   - **All low-level real-time rendering features belong here** (NDI output, GPU readback, etc.)

### Desc Pattern

Many objects have two versions:
- A `Desc` (descriptor) generated by the Compiler, without coupling to wgpu
- The actual object created by the Runtime from the descriptor
- Example: `BindGroupDesc` -> `BindGroup`

## Coding Guidelines

### Error handling
- **Never panic, even on programming errors** - use `debug_assert!` + `Result`. No `panic!()`, no `.unwrap()`, no `.expect()` on fallible operations. Exception: `todo!()` and `unimplemented!()` are fine for marking unfinished code paths. When `.unwrap()` is truly safe (e.g. `from_utf8` on known-ASCII data), always add an inline comment to the right of the call in the form `// unwrap() is safe: <reason>`
- **Strongly prefer `Result` over silent fallbacks** - don't use `unwrap_or(default)` when the fallback hides bugs
- Project has its own `Error` and `Result` types in `src/packages/utils/src/error.rs` - use those instead of `anyhow`

### Naming and style
- Avoid abbreviations (e.g. `encoder` not `enc`, `internal_variables` not `internal_vars`). In match arms use short but clear names (e.g. `data`/`meta` not `d`/`m`)
- Closure parameters: prefer a descriptive name (`predicate`, `compare`, `transform`, `keep`, ...) when the role is specific. When it isn't, use `callback` rather than the conventional short `f` - readability wins over the stdlib convention
- Encode units in variable names when there's no dedicated type (e.g. `sample_rate_in_hertz` not `sample_rate`)
- Include the return type in getter names when the type isn't obvious (e.g. `time_in_seconds_f64()` not `time_in_seconds()`)
- Name a function for its contract, not a vague verb - `is_`/`has_` return a `bool` to branch on; `verify_` returns `Result` and errors when the condition doesn't hold. Avoid bare `check_`, it hides whether the function returns a bool, errors, or panics (e.g. `verify_no_unexpanded_image_calls` not `check_unexpanded_image_calls`)
- Use dedicated Rust types for units when they exist (e.g. `std::time::Duration` not `f32` for durations)
- Prefer `i64` over `f32`/`f64` for time accumulation - floats lose precision, integers don't. Store nanoseconds as `i64`, convert to float only at boundaries (e.g. GPU uniforms)
- Stick to basic ASCII - use `-` not `–`/`—` (en/em dash), `->` not `→`
- Use raw strings (`r"..."`) for multi-line string constants instead of `\n` escape sequences
- Don't put long string on several lines by escaping the line break
- Try to avoid intermediate variables like `let x = ctx.field;` when the variable is only used in one place - use `ctx.field` directly ; unless it really helps readability
- Use enums instead of bools for classification (e.g. `NodeKind::Cpu`/`NodeKind::Gpu` not `is_gpu() -> bool`)
- No default trait implementations for classification methods (e.g. `kind() -> NodeKind`): each implementor must explicitly specify
- Always list all enum variants explicitly in `match` - never use `_` catch-all, especially for `Value`/`ValueMetadata`, to get a compile error when adding a new variant
- Use explicit `impl Default` when each field's default value is a design choice worth seeing in the code - e.g. `is_paused: false` documents that "starts unpaused" was deliberate, not just `bool::default()`. Typical fits: settings, configuration, metadata, behavior-tuning structs. Add `#[allow(clippy::derivable_impls)]` to silence the clippy warning. `#[derive(Default)]` for internal state where field defaults are uninteresting: caches, registries, accumulators (`HashMap::new()`, `Vec::new()`, `None`, `0`), builders filled incrementally, tuple structs.

### Code organization
- Define helper functions below the functions that call them, not above - read top-down from high-level to low-level
- When a variable (or a few) is only used within a small contiguous section of a larger function, wrap that section in a bare `{ }` block so the binding's scope matches its use and doesn't leak into the rest of the function. Extracting a named helper function is sometimes the better answer, but a bare block is fine when the code is simple and doesn't earn a name and doesn't clutter the function too much.
- Don't delete existing TODO comments when refactoring, nor all the other comments. It's VERY IMPORTANT to preserve them as much as possible. Only remove TODO comments when we are done implementing them.
- TODOs/HACKs tied to a specific line or block of code go as `// TODO` or `// HACK` comments inline; larger ideas, future work, or open questions not tied to one spot go in `obsidian-vault/Coollab/` via `/obsidian-note`
- Tag TODO/HACK comments with their topic: `// TODO(Audio)`, `// HACK(Compiler)`. Lets you grep all TODOs for a topic when working on it
- Don't add obvious/redundant comments - trust the code to be readable. Section-level comments explaining big blocks are welcome (e.g. "Execute all nodes in topological order")
- Doc comments (`///`) describe *what* and *why*, not *how*. Implementation details go in regular comments (`//`) above the relevant code. **STRONGLY LEAN TOWARDS BREVITY**, or don't even right anything at all :
  - **A `///` doc comment exists only to tell a caller something the name + types don't already say** - a gotcha, a limitation, a non-obvious contract/precondition, units, error conditions. If the name and signature fully convey the contract, write no doc comment at all: a comment that only restates the signature is worse than none. This is the rule for `pub` items in library crates too. Private items: same bar.
  - **Lead with the non-obvious part - don't preface it with a sentence that re-states the name.** Drop the "Expand a single image call ..." opener and start at "Returns `None` when ...". The first words of the doc should be something the name didn't already tell the reader.
  - **A doc that narrates what the function does earns nothing, even with a *why* mixed in** - if it reads as a walkthrough of the code's steps, strip it to the caller-facing contract or delete it outright. A *why* the caller doesn't need moves out of the `///`: to a `//` by the line it explains *only* when the code doesn't already make it obvious (external/domain knowledge the reader can't infer from the code); when the code itself shows the why, write nothing.
  - **Don't name who uses the code** - "Used by Switcher on scene change", "called from the render loop", etc. The doc states the item's own contract; the caller list goes stale as call sites change and isn't something a caller needs. If a specific caller's need is the only reason a behavior exists, document the behavior, not the caller.
  - **Keep doc comments concise - a sentence or two.** Design rationale, alternatives considered, and history ("the old code did X") do NOT belong in doc comments - they go in a post-mortem. Don't restate the rationale of a design in the doc comment of every field/function it touches; state the caller-facing contract and, if useful, link the post-mortem. When several items share a limitation, put it on the one they link to (e.g. the function), not duplicated on each.
  - **Don't enumerate everything a function does in its doc comment** - give one representative example and "etc." (e.g. "Rename OpenGL spellings to Vulkan (`texture2D` -> `texture`, etc.)"). The exhaustive list lives in the code, where it can't drift out of sync.
  - **No code extracts in doc comments** - don't paste type declarations or struct bodies into a `///` or `//!`; they go stale and force two copies to stay in sync. Name the type and let the reader open the source.
- **Always cite a post-mortem by filename in backticks, never by bare number** - `` `21-ISF Image Sampling Macro Expansion.md` ``, not "post-mortem 21". Applies everywhere: `//` comments, `///` docs, `//!` blocks, and AGENTS.md itself. The name survives renumbering and is grep-able; a bare number is neither.
- **A caveat about what a function deliberately does *not* do belongs in the `///` doc when a *caller* needs to know it** - it's a limitation/contract they rely on (e.g. "`flip_y` does NOT flip `texture2DRect`; pixel-coord sampling is the caller's responsibility"). Only when the caveat matters solely to someone *editing* the function (a pure implementation note) does it go in a `//` comment inside instead. The test is audience, not "is it a caveat".
- **Each crate's entry point gets a `//!` block** (`lib.rs` for libraries, `main.rs` for apps) with one paragraph of orientation: what the crate or app is for, the main entry point or pattern, optional pointer to a relevant Post-Mortem - and nothing more. Not a usage / how-to-run guide, and not a feature or per-section rundown that duplicates the comments living next to the code.
- **A non-entry module `//!` is optional and must earn its place** - say what the module is for conceptually, or surface a non-obvious relationship the code doesn't show (e.g. "generic compat lives in `glsl::foreign_glsl_fixes`"), and nothing more. Never list the module's own items or restate what each does - the code is that listing. Post-mortem pointers belong on the relevant function, not duplicated in the module header. If there's nothing to add beyond what the items already show, write no `//!` at all.
- Comment placement: a comment explaining *why* a specific line is the way it is (an annotation on that line) goes to the right of it. A comment explaining *what* the following code does (introducing a block) goes on its own line above.
- Always use `ImageSize` instead of separate `width`/`height` fields
- Hardcode constants when values don't need runtime configurability - use `const` at module level only when there are multiple uses or when the name adds clarity that isn't obvious from context
- Prefer tuples over single-use wrapper structs for function return types
- Avoid implicit boolean proxies - don't use numeric comparisons like `count > 3` to mean "has custom X". Add an explicit boolean field
- Don't duplicate data across structs - if struct A produces struct B, don't copy fields to B that the caller can read from A directly
- File organization in library crates: group tightly-coupled files into a folder, especially when most of them are implementation details behind a small public API - `mod.rs` re-exports the entry points via `pub use`, implementation files stay private. Otherwise keep files flat at the crate root. The decision is about directory layout, not namespacing - a `pub use` statement can flatten any namespace later, so what matters is where files live on disk. Example: `compiler::isf` is a 7-file folder hiding the implementation details of the public `compile` entry point (see `78-ISF Compiler Split.md`).
- Flatten submodules in library crates (e.g. `utils`) - declare them with `mod foo;` and re-export with `pub use foo::*;` so callers write `utils::display_filename(...)`, not `utils::path::display_filename(...)`. Only keep a submodule public (`pub mod foo;`) when its name actually adds disambiguation at the call site (e.g. `utils::foldwatch::Watcher`)

### Rust-specific
- Prefer closures over free functions when the logic is only used in one place and benefits from capturing local state
- Prefer `create_buffer_init` over `create_buffer` + `write_buffer` for first-time GPU buffer creation
- Always use `TexturePool::acquire()` to get textures - never call `device.create_texture()` directly
- Pass by reference when possible - check if the callee accepts `&T` before cloning
- No unsafe or leaked memory for library workarounds - prefer simpler approaches (e.g. re-parse each frame) over `unsafe impl` or `Box::leak`
- Don't add redundant `new()` constructors that only call `default()` - just derive/implement `Default` and use `T::default()` directly
- Don't recreate shared resources in leaf functions - pass them as parameters from the owner (e.g. `&mut MipmapGenerator` threaded from `Runtime`)
- Use `ImageLibrary::get_flat_color()` for placeholder/fallback images (e.g. transparent 1x1) - don't create `ImageData` from scratch, the library caches them
- Use the `derivative` crate for `#[derive(Derivative)]` when you need per-field control over `Debug` or `Default` (e.g. ignoring a non-Debug field, setting a non-zero default). Available workspace-wide

### Error reporting
- **Compiler and Runtime must report all errors via `Result`** - never use `tracing`, `eprintln!`, or `println!` for error reporting. Errors must be machine-detectable so the test suite can catch them

### Testing
- **Add snapshot tests** when adding new compiler/runtime features or fixing rendering bugs
- **Don't run the test suite eagerly during development** - `/end-session-recap` runs the full tests + clippy pass once at the end. Only run tests mid-task when a change you just made has a good chance of having broken them; otherwise leave verification for the recap. When you do run, target the specific file/folder (`cargo run -p tests -- --file Name` / `--folder dir` from `src/`), not the whole suite. (Running the single targeted test you're TDD-ing is fine - this rule is about avoiding broad, low-value reruns on a slow machine.)
- **Run tests in debug, never `--release`** - CI runs them in debug, and debug catches more (overflow checks, `debug_assert!`s firing). Release would skip exactly the assertions a refactor wants to surface
- **Don't run `cargo clippy` mid-task** - `/end-session-recap` runs it once at the end. Repeating it in between is wasted minutes on a slow machine. Plain `cargo build` already surfaces compiler warnings; clippy adds the lint pass on top and belongs at the recap boundary
- **Interpret failures as judgment calls** - when a test breaks, decide whether the change is intended or a regression. Weigh both options seriously. Ask the user whenever there is the slightest doubt before updating reference images
- **ISF snapshot tests are reference-matched, not arbitrary** - Coollab must visually match the reference ISF implementation. Visible image diffs are regressions, never reference updates. Only sub-perceptual changes (a handful of pixels with near-zero channel difference) are acceptable, and even those must be surfaced to the user before refreshing the ref
- **Prefer TDD for all non-UI code** - `compiler`, `runtime`, `utils`, `variables`, `runtime_desc`, every package except the `editor` app. Write the test first, then make it pass. For compiler changes especially, assert the expected `RuntimeGraphDesc` shape before writing the code that produces it. Only UI/glue code in the editor can skip TDD
- **Add many unit tests, but only for non-trivial logic**, especially in the `compiler` crate - arithmetic, branching, parsing, state machines, edge cases. See below for what to skip.
- **Test assertions**: prefer `assert!(result.is_err())` over `assert!(error.contains("specific text"))` - just check that an error occurred, don't over-specify the message
- **Test behavior, not implementation.** Before writing a test, ask: *what bug would this catch that I can't see by reading the function?* If you can't answer concretely, skip the test. A good test fails on a real bug and survives cosmetic refactors. Specifically:
  - **Skip tests for trivial wrappers.** One-line forwarders like `self.min.unwrap_or(0.0)`, `Self { width, height }` from a destructured tuple, derived `PartialEq` / `From`, or single-variant constructors like `new_ndi(id)` don't need tests. Reading the function tells you everything the test would.
  - **Skip tests that mirror `Default::default()`, `pub const ZERO`, or a constructor's struct literal.** Asserting back the exact field values written in the definition catches no bug — only blocks legitimate refactors.
  - **Don't assert on exact format strings.** `assert_eq!(label, "DELL - 3840x2160")` breaks when someone swaps `-` for `|` or changes spacing. Assert the meaningful parts are present (`label.contains("DELL")`, `label.contains("3840")`), not the whole rendered string. Same for user-facing names, log lines, and any "for display" output.
  - **Do test:** edge cases (overflow, empty input, division by zero, boundary values), documented invariants (e.g. enum hash uses underlying int not index), real algorithms with pinned outputs (FNV-1a stability hashes) and error paths.

### Package names
Cargo package names match directory names - no `coollab-` prefix: `compiler` (not `coollab-compiler`), etc.

### Dependencies
- **Declare external dependency versions in the workspace `Cargo.toml`** (`[workspace.dependencies]`) and reference them from package `Cargo.toml` via `{workspace = true}`.
- **Use the latest version when adding a new dependency** - check crates.io first, e.g. `cargo search <crate> --limit 1`

### Conventions
- The Obsidian vault (`obsidian-vault/Coollab/`) is read-only outside the `/obsidian-note` and `/todos-cleanup` commands. Don't edit it directly.
- `communication/deliverables/` holds discrete pieces of communication work — residency / call-for-projects submissions, public announcements, press kits, etc. Each subfolder is one such piece. `communale-2026-application/` is a working template (HTML + CSS + `puppeteer-core` PDF export script): copy that folder as a starting point for a new submission. For announcements with multiple format variants (Instagram, Steam, blog), see `Coollab-2-0-Announcement/` for an example of the lighter HTML-cards layout.
- `private/` is gitignored and is where each dev keeps their own personal scraps (e.g. `wip.md`). Don't edit other devs' files in here.
- After implementing a plan, run `/end-session-recap` (or at minimum offer it as a one-line suggestion). Most sessions produce something worth capturing — a learning, a gotcha, a post-mortem, a vault note, a TODO cleanup — so the default is to recap. Skip only for trivial work with nothing to dispatch (a one-line typo fix, a rename with no surprises).

## Code Quality

- Code quality is a top priority. Feel free to refactor all the existing code if it allows you to do what you need to do in a nicer way. Don't feel forced to work around existing code. You **MUST** always reconsider before proposing/implementing a workaround or hack, and try to find more elegant solutions, and propose both : the big refactor that makes things clean, and the simple hacky solution.
- **Don't avoid a change because it's a breaking change or touches a lot of code.** This is a pre-1.0 codebase with no external API stability to preserve - the cost of updating call sites is never a reason to keep an inferior design. Choose the right long-term solution regardless of the short-term churn. Concretely: *want* to change a function's signature (or a type, trait, or enum) when it makes the design nicer, rather than bolting on an overload or an optional parameter to avoid editing callers. The compiler points you at every site that needs updating.
- Prefer simplicity over abstraction: avoid convoluted systems that new developers would struggle to understand
- **`src-external/` forks (e.g. naga, egui-snarl)**: prefer leaving upstream code untouched so we can pull updates without merge pain. Two exceptions:
  - **Deep problems** that can't be properly fixed without touching the fork (the alternative would be an ugly workaround on our side) - edit upstream code directly.
  - **Lints/warnings in our own commits to the fork** (features we added on top of upstream, e.g. the `wip` commits on `Coollab-Art/egui-snarl`) - fix them like any other code we author. They're ours, not upstream's; there's no merge pain because the fix lands in our own patch.
  - For lints/warnings in upstream code, prefer pinning to an older revision or submitting a fix upstream over patching the fork locally. If you must patch locally (e.g. CI is blocked), make the change as small as possible (`#[allow(...)]` with a comment is usually less disruptive than refactoring upstream code).
- **User-facing error messages should propose a fix, not just describe the problem.** E.g. "FFmpeg not found - install via `brew install ffmpeg` or set `FFMPEG_DIR`", not "FFmpeg not found".
- **Don't name "Coollab" in error messages outside the `editor` and `player` apps.** The shared packages (`compiler`, `runtime`, `utils`, ...) may be reused in other applications, so their errors must be product-agnostic - say "we do not support X" / "X is not supported", not "Coollab does not support X". (Generated GLSL identifiers like `_coollab_*` are fine - they're internal names, not user-facing text.)
- **Invest in debug tools.** They pay off later, and many of them (history viewers, registry inspectors, etc.) are also useful to power users - keep them in the final build rather than gating them behind a debug feature flag.

## Gotchas

- **naga::FastHashMap** - naga uses its own HashMap type, must use `naga::FastHashMap` for naga API params (not `std::HashMap`)
- **PingPongTexture ordering** - bind groups must be created BEFORE `acquire_for_write_and_swap_textures()`
- **Bind group limit is 8** (wgpu hard cap). Currently solved by packing into 2 groups (shared + per-pass)
- **Don't manipulate GLSL source byte-by-byte** - the `bytes[i] as char` / manual paren-matching pattern corrupts non-ASCII (each pass doubles non-ASCII bytes -> exponential blow-up, see `26-Early Comment Stripping.md`). All GLSL transforms go through the AST: `glsl::ast::parse` -> `&mut TranslationUnit` visitors -> `ast::emit`. The old byte-level path is gone; don't reintroduce it. See `79-GLSL AST.md`
- **glsl-lang rejects non-ASCII in code, strips it in comments** - the lexer errors on a non-ASCII byte in code (terse `invalid token`) but accepts and discards non-ASCII inside comments. So `glsl::ast::parse` already removes the byte-level comment-stripping `26-Early Comment Stripping.md` needed, and `check_for_non_ascii` runs only on the parse-error path (over raw source) to turn `invalid token` into a clear "GLSL only allows ASCII outside comments" message. See `79-GLSL AST.md`
- **wgpu doesn't return errors from GPU resource creation** - `create_render_pipeline()`, `create_shader_module()`, etc. return "invalid" objects on failure and report errors asynchronously. Use `push_error_scope()` / `pop_error_scope()` to catch them (see `make_render_pipeline()` and `27-Wgpu Error Handling.md`)
- **`create_buffer_init` panics on device loss** - `create_buffer_init` internally uses `mapped_at_creation: true` + `get_mapped_range_mut()`, which panics synchronously if the buffer is invalid (e.g. after device loss). The device loss check in `render()` prevents this in normal flow. If you need a panic-free alternative, use `create_buffer(mapped_at_creation: false)` + `queue.write_buffer()` which routes errors to the uncaptured handler instead (at the cost of an extra staging copy). For large buffers where zero-copy matters, you'd need `create_buffer(mapped_at_creation: true)` with an error scope + device loss check before calling `get_mapped_range_mut()`
- **Mipmap contract** - any texture with `mip_level_count > 1` must have mipmaps regenerated after every write. Currently 2 call sites: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`. If you add a new write path, add `generate_mipmaps()` there too (see `24-Mipmap Generation and LOD Bias.md`)
- **winit `request_redraw()` ignored for unfocused windows on Windows** - render directly from `about_to_wait()` instead. See `48-Wrapping Shell.md`
- **Variable IDs must be deterministic** - `VariableId` suffixes use `stable_hash_two_strings(isf_name, variable_NAME)` (FNV-1a). Do NOT use `rand::random()` or `DefaultHasher` - random IDs break project save/restore, and `DefaultHasher` is not stable across Rust versions. See `64-Project Save-Load.md`
- **ffmpeg EAGAIN matching** - `ffmpeg::Error::Other { errno }` stores the **positive** POSIX error code (the wrapper calls `AVUNERROR` internally). Match against `libc::EAGAIN`, NOT `AVERROR(EAGAIN)`.
- **CPU-only nodes need GPU upload for presentation** - nodes like `RtnVideoPlayer` produce CPU-only `ImageData`. The render loop must call `Runtime::as_gpu_texture()` before blitting to the surface. See `66-Video Playback Node.md`
- **Y-coordinate convention** - Y-flip is split across vertex shader / `gl_FragCoord` / sampling functions / imported images / output blit. Adding another flip is almost always wrong - consult `post-mortems/18-ISF Y-Flip Fix for Ping-Pong Textures.md` first
- **Version caching contract** - every `RuntimeNode::version()` must hash ALL inputs (dependency versions, variable hashes, render_size). Forgetting an input means stale cached output. See `post-mortems/5-Node Output Caching.md`. Pin-fed dependencies (everything in the `inputs: &[&VersionedData]` slice) are hashed via `inputs[i].version`. Non-pin dependencies still go through `VersionContext`: variables via `variable_hash`, render-size via `hash_render_size_dependencies`, `Source<T>` parameters via `hash_source` (the literal for `Constant`, the bound variable's value for `Variable`). Skipping any one means a change to that input won't invalidate the node. See `83-Node Parameters as Variables.md` and `84-Pure Node Inputs.md`.
- **String/Path variables are CPU-only** - they can't live in a UBO, so they're rejected at the GPU gatekeeping sites (`glsl_type`/`ubo_type_override` in `glsl/ubo_layout.rs`, `write_value_ubo_bytes` in `rtn_uniform_buffer.rs`) with `debug_assert` + a loud sentinel. Binding one to a shader uniform is a compiler bug, not a runtime error. See `83-Node Parameters as Variables.md`
- **Lock ordering** - in `render_loop.rs`, acquire Runtime first, then Blackboard, and only hold Blackboard long enough to clone a snapshot for `render()`. Never hold Blackboard while blocking on Runtime. See `post-mortems/60-Lock Contention and Image Preloading.md`
- **Surface color space** - `TextureBlitter::blit()`'s `src_is_srgb` parameter chooses between two fragment entry points. Surface format is picked by `prefer_non_srgb_surface_format()` to avoid the conversion. See `post-mortems/59-Surface Color Space Handling.md`
- **Command encoder batching** - consecutive GPU nodes share one `wgpu::CommandEncoder`. Flushed only when a CPU node depends on a GPU node's output, or at end-of-frame. CPU/GPU `kind()` drives the decision
- **RuntimeGraphDesc needs system variables** - the runtime panics with `global_time_speed system variable missing or wrong type` if Date / global_time_speed aren't on the graph. `compile_isf` adds them internally; any other producer (runtime graph tests, future scene loaders, future deserializers) must call `compiler::system_variables::add_system_variables` themselves. In the test infrastructure use the `new_graph()` helper instead of `RuntimeGraphDesc::default()`. See `80-Runtime Graph Snapshot Tests.md`.
- **Render size is enforced at the output boundary, not by a graph node** - `Runtime::render` fits the final output to the requested `render_size` (Fit/letterbox) automatically. Data-source nodes (`LoadImage`, `VideoPlayer`) and ISF passes with a custom WIDTH/HEIGHT produce images at their own size; that's fine, the boundary resizes the result. So a compiler / scene-builder must NOT inject a resize node to match render_size, and any new graph producer gets correctly-sized output for free. Conversely, only the final returned image is guaranteed to equal render_size - a node's output mid-graph is not. See `81-Render Size at the Output Boundary.md`.
