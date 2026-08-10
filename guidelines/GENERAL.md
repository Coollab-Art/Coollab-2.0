# Coollab - Coding Guidelines

The "how to write code in this codebase correctly" rules: code-quality philosophy, coding/naming/error/comment/test guidelines, and the cross-cutting gotchas. Auto-loaded into context via `@guidelines/GENERAL.md` in `AGENTS.md`; re-read in full with `/reload-guidelines` when context gets long.

**These are defaults, not laws.** When a guideline is clearly wrong for the case at hand, break it - and say so in the moment, naming the rule and why it doesn't fit. Silent compliance that yields worse code is the failure; a flagged, reasoned deviation is not.

**Area deep-dives** - subsystem-specific rules and gotchas live in on-demand files, not here. Read the relevant one *before* working in that area:
- `guidelines/ir-architecture.md` - compiler / IR / graph: pin model, op/desc collapse, pure ops, baked Ir, node creation, version-caching contract.
- `guidelines/runtime.md` - runtime package (GPU, video, execution, output): preferred APIs, bind groups, wgpu error handling, mipmaps, encoder batching, render-size boundary, etc.
- `guidelines/glsl.md` - shader compilation: GLSL AST, glsl-lang, naga reflection/versioning, Y-flip.
- `guidelines/testing.md` - the `tests` app: the TDD workflow, how to shape a graph test, reference-image rules.
- `guidelines/build-ci.md` - build tooling / CI: cargo wrappers, build scripts, sccache, GitHub Actions.

## Code Quality

**CODE QUALITY IS A TOP PRIORITY**. Strongly prefer refactoring the existing code if it allows you to do what you need to do in a nicer way. **Never** feel forced to work around existing code. You **MUST** always reconsider before proposing/implementing a workaround or hack, and try to find more elegant solutions, and propose both : the big refactor that makes things clean, and the simple hacky solution. **Don't avoid a change because it's a breaking change or because it touches a lot of code.** This is a pre-1.0 codebase with no external API stability to preserve, and only one developer - the cost of updating call sites is never a reason to keep an inferior design. Choose the right long-term solution regardless of the short-term churn. Concrete example: *want* to change a function's signature (or a type, trait, or enum) when it makes the design nicer, rather than bolting on an overload or an optional parameter to avoid editing callers. The rust compiler points you at every site that needs updating.

## Coding Guidelines

- **During refactors, don't preserve incidental properties of the old code** - binding/field ordering, grouping, iteration order, generated-name spelling - unless you verify something actually depends on them. Building mechanism to preserve such a property (a `reserve_*`/reorder helper) is worse than letting it drift: it encodes a false constraint that future readers will treat as real. If a snapshot test is the only dependent, say so and ask whether to refresh the snapshot instead.
- **Invest in debug tools.** They pay off later, and many of them (history viewers, registry inspectors, etc.) are also useful to power users - keep them in the final build rather than gating them behind a debug feature flag.
- **`src-external/` forks (e.g. naga, egui-snarl)**: prefer leaving upstream code untouched so we can pull updates without merge pain. One exception: **Deep problems** that can't be properly fixed without touching the fork (the alternative would be an ugly workaround on our side) - edit upstream code directly. Then consider making a PR to upstream.
- No unsafe or leaked memory for library workarounds - prefer simpler approaches (e.g. re-parse each frame) over `unsafe impl` or `Box::leak`
- When a variable (or a few) is only used within a small contiguous section of a larger function, wrap that section in a bare `{ }` block so the binding's scope matches its use and doesn't leak into the rest of the function. Extracting a named helper function is sometimes the better answer, but a bare block is fine when the code is simple and doesn't earn a name and doesn't clutter the function too much.
- Hardcode constants when values don't need runtime configurability - use `const` at module level only when there are multiple uses or when the name adds clarity that isn't obvious from context
- Prefer tuples over single-use wrapper structs for function return types
- Don't duplicate data across structs - if struct A produces struct B, don't copy fields to B that the caller can read from A directly
- File organization in library crates: group tightly-coupled files into a folder, especially when most of them are implementation details behind a small public API - `mod.rs` re-exports the entry points via `pub use`, implementation files stay private. Otherwise keep files flat at the crate root. The decision is about directory layout, not namespacing - a `pub use` statement can flatten any namespace later, so what matters is where files live on disk. Example: `compiler`'s `isf` is a 7-file folder hiding the implementation details of the public `compile` entry point (see `78-ISF Compiler Split.md`).
- Flatten submodules in library crates (e.g. `utils`) - declare them with `mod foo;` and re-export with `pub use foo::*;` so callers write `utils::display_filename(...)`, not `utils::path::display_filename(...)`. Only keep a submodule public (`pub mod foo;`) when its name actually adds disambiguation at the call site (e.g. `utils::foldwatch::Watcher`)
- Prefer closures over free functions when the logic is only used in one place and benefits from capturing local state
- Pass by reference when possible - check if the callee accepts `&T` before cloning
- Don't recreate shared resources in leaf functions - pass them as parameters from the owner (e.g. `&mut MipmapGenerator` threaded from `Runtime`)
- `new()` vs `Default`: **prefer `new()` at call sites** - it's where callers and IDEs look, and it reads as "construct one" rather than "a meaningful default value". All compiler graph types (`IrGraph`, `DataGraph`, and every `Dtn*` node) are construct-then-populate, so they expose a `new()`; call `new()`, never `default()`. Since a no-arg `new()` trips `clippy::new_without_default`, don't fight the lint with `#[allow]` - also `#[derive(Default)]` on the type and let `new()` just return `Self::default()`. So these types have *both*: `Default` keeps clippy happy, `new()` is what you call. (For a pure value type whose empty/zero form is itself the meaningful default and that has no construction step, just derive/impl `Default` and use it directly - no `new()` needed.)
- Use the `derivative` crate for `#[derive(Derivative)]` when you need per-field control over `Debug` or `Default` (e.g. ignoring a non-Debug field, setting a non-zero default). Available workspace-wide
- Avoid implicit boolean proxies - don't use numeric comparisons like `count > 3` to mean "has custom X". Add an explicit boolean field
- Use dedicated Rust types for units when they exist (e.g. `std::time::Duration` not `f32` for durations)
- Encode units in variable names when there's no dedicated type (e.g. `sample_rate_in_hertz` not `sample_rate`)
- Include the return type in getter names when the type isn't obvious or when two functions are only distinguished by return type (e.g. `time_in_seconds_f64()` and `time_in_seconds_i64()` not `time_in_seconds()`)
- Name a function for its contract, not a vague verb - `is_`/`has_` return a `bool` to branch on; `verify_` returns `Result` and errors when the condition doesn't hold. Avoid bare `check_`, it hides whether the function returns a bool, errors, or panics (e.g. `verify_no_unexpanded_image_calls` not `check_unexpanded_image_calls`)
- Prefer `i64` over `f32`/`f64` for time accumulation - floats lose precision, integers don't. Store nanoseconds as `i64`, convert to float only at boundaries (e.g. GPU uniforms)
- Use enums instead of bools for classification (e.g. `NodeKind::Cpu`/`NodeKind::Gpu` not `is_gpu() -> bool`)
- No default trait implementations for classification methods (e.g. `kind() -> NodeKind`): each implementor must explicitly specify
- Always list all variants explicitly in a `match` on one of our own data-model enums (`Value`, `ValueMetadata`, `IrNode`, etc.) - never use `_` catch-all, to get a compile error when adding a new variant. A `_` arm is fine on external/foreign enums where we genuinely only care about a few variants. Also fine on our own enums when the match singles out one (or a few) variants and every other variant - present *and* future - gets identical treatment (typically an error or default): a bound catch-all (`value => Err(...)`) is clearer than a 20-variant list and stays correct as variants are added, because the exhaustive list would only ever paste each new variant into the same arm. When you extract a *single* variant and bail on the rest, prefer `let-else` (`let Value::X(x) = &value else { return Err(...) };`) over a two-arm match - it keeps the happy path unindented; reserve the bound catch-all for matches that still have several real arms.
- Use explicit `impl Default` when each field's default value is a design choice worth seeing in the code - e.g. `is_paused: false` documents that "starts unpaused" was deliberate, not just `bool::default()`. Typical fits: settings, configuration, metadata, behavior-tuning structs. Add `#[allow(clippy::derivable_impls)]` to silence the clippy warning. Use `#[derive(Default)]` for internal state where field defaults are uninteresting: caches, registries, accumulators (`HashMap::new()`, `Vec::new()`, `None`, `0`), builders filled incrementally, tuple structs.

### Error handling

- **Never panic, even on programming errors** - use `debug_assert!` + `Result`. No `panic!()`, no `.unwrap()`, no `.expect()` on fallible operations. Exception: `todo!()` and `unimplemented!()` are fine for marking unfinished code paths. When `.unwrap()` is truly safe (e.g. `from_utf8` on known-ASCII data), always add an inline comment to the right of the call in the form `// unwrap() is safe: <reason>`. Exception: the `tests` app is for devs only so it's okay (and preferred) to panic on errors.
- **Strongly prefer `Result` over silent fallbacks** - don't use `unwrap_or(default)` when the fallback hides bugs
- **All packages must report all errors via `Result`** - never use `tracing`, `eprintln!`, or `println!` for error reporting. This allows each app (editor, tests, etc.) to decide how to handle them.
- Project has its own `Error` and `Result` types in `src/packages/utils/src/error.rs` - use those instead of `anyhow`
- **User-facing error messages should propose a fix, not just describe the problem.** E.g. "FFmpeg not found - install via `brew install ffmpeg` or set `FFMPEG_DIR`", not "FFmpeg not found".
- **Don't name "Coollab" in error messages outside the `editor` and `player` apps.** The shared packages (`compiler`, `runtime`, `utils`, ...) may be reused in other applications, so their errors must be product-agnostic - say "we do not support X" / "X is not supported", not "Coollab does not support X". (Generated GLSL identifiers like `_coollab_*` are fine - they're internal names, not user-facing text.)

### Comments

- Don't delete existing TODO comments when refactoring, nor all the other comments. It's VERY IMPORTANT to preserve them as much as possible. Only remove TODO comments when we are done implementing them.
- TODOs/HACKs tied to a specific line or block of code go as `// TODO` or `// HACK` comments inline; larger ideas, future work, or open questions not tied to one spot go in `obsidian-vault/Coollab/` via `/obsidian-note`
- Tag TODO/HACK comments with their topic: `// TODO(Audio)`, `// HACK(Compiler)`. Lets you grep all TODOs for a topic when working on it
- Don't add obvious/redundant comments - trust the code to be readable. Doc comments (`///`) **STRONGLY LEAN TOWARDS BREVITY**: a sentence or two telling a caller something the name + types don't already say, or nothing at all.
- The detailed comment-quality rules live in `guidelines/comments.md` - applied strictly by `/code-review` and `/dev-doc`; no need to re-read it while writing code.

### Naming and style

Purely cosmetic conventions - they don't change behavior, they keep the codebase coherent.

- Avoid abbreviations (e.g. `encoder` not `enc`, `internal_variables` not `internal_vars`). In match arms use short but clear names (e.g. `value`/`meta` not `v`/`m`). **This applies to prose in comments and docs too** - write "identifier", not "ident", even when the surrounding code touches `syn`'s `Ident` (an external API name we can't rename is no licence to abbreviate our own writing).
  - **Unless the abbreviation *is* the standard form for the concept - then it's the better name, not a tolerated one.** The test is whether a reader recognizes it instantly and would find the expansion unfamiliar: `uv`, `id`, `min`/`max`, `rgb`, and in shaders `in`/`out`, `dist`, `light_dir`, `diff`/`spec`.
- Name a node (or the pin it produces) for what it *is*, never for the role it happens to play - `let side_by_side = side_by_side(...)`, then `graph.set_output(side_by_side)`, never `let output = ...`.
  - A *composite* node is named for the contract it hands back, not the machinery it assembles to get there - `DtnMeshPass` expands into a render pass **plus** a pipeline, layouts, bind groups and buffers, and is still a `*Pass` because a render pass is what it returns and how callers manipulate it (`144-Mesh Pass Naming.md`).
- Closure parameters: prefer a descriptive name (`predicate`, `compare`, `transform`, `keep`, ...) when the role is specific. When it isn't, use `callback` rather than the conventional short `f` - readability wins over the stdlib convention
- Define helper functions below the functions that call them, not above - read top-down from high-level to low-level
- Try to avoid intermediate variables like `let x = ctx.field;` when the variable is only used in one place - use `ctx.field` directly ; unless it really helps readability
- Stick to basic ASCII - use `-` not `–`/`—` (en/em dash), `->` not `→`
- Use raw strings (`r"..."`) for multi-line string constants instead of `\n` escape sequences
- Don't put long string on several lines by escaping the line break
- Cite a guidelines file with its folder - `guidelines/runtime.md` - when the surrounding text doesn't already establish it (code comments, post-mortems, vault notes): a bare `runtime.md` is ambiguous with crate and module names. Inside the `guidelines/` folder itself, or in a list that just named the folder, the bare name is fine. Post-mortems and vault notes are always cited bare - those filenames are unique.
- Don't use a fully-qualified path at the call site (`values::prelude::hash_value(...)`) - add a `use` import and call the short name (`hash_value(...)`). Only keep a qualified path when it genuinely disambiguates (two items with the same name in scope)

### Dependencies

- **Declare external dependency versions in the workspace `Cargo.toml`** (`[workspace.dependencies]`) and reference them from package `Cargo.toml` via `{workspace = true}`.
- **Workspace pins the version; the consuming crate picks the features.** Keep `[workspace.dependencies]` to a bare version (`strum = "0.28"`) and enable features per crate (`strum = {workspace = true, features = ["derive"]}`), like `serde`. Features unify across the build graph so this doesn't change what compiles, but it documents what each crate actually needs and stays correct if a crate is ever built in isolation.
- **Use the latest version when adding a new dependency** - check crates.io first, e.g. `cargo search <crate> --limit 1`
- **Check the license when adding a new dependency** - copyleft is not acceptable (e.g. `dssim-core` is AGPL-3.0 and was rejected for SSIM comparison in favor of `image-compare`; see `77-CI Tests and Release Builds.md`)

### Testing

- **Add snapshot tests** when adding new compiler/runtime features or fixing rendering bugs
- **Don't run the test suite eagerly during development** - `/end-session-recap` runs the full tests + clippy pass once at the end. Only run tests mid-task when a change you just made has a good chance of having broken them; otherwise leave verification for the recap. **A rename that compiles needs no test run at all** - there is nothing for the tests to catch that the type checker didn't. When you do run, target the specific file/folder (`cargo run -p tests -- --file Name` / `--folder dir` from `src/`), not the whole suite. (Running the single targeted test you're TDD-ing is fine - this rule is about avoiding broad, low-value reruns on a slow machine.)
- **Run tests in debug, never `--release`** - CI runs them in debug, and debug catches more (overflow checks, `debug_assert!`s firing). Release would skip exactly the assertions a refactor wants to surface
- **Don't run `cargo clippy` mid-task** - `/end-session-recap` runs it once at the end. Repeating it in between is wasted minutes on a slow machine. Plain `cargo build` already surfaces compiler warnings; clippy adds the lint pass on top and belongs at the recap boundary
- **Interpret failures as judgment calls** - when a test breaks, decide whether the change is intended or a regression. Weigh both options seriously. Ask the user whenever there is the slightest doubt before updating reference images. How to shape a test, and what the ISF references do and don't allow, are in `guidelines/testing.md`
- **Prefer TDD for all non-UI code** - `compiler`, `runtime`, `utils`, `variables`, every package except the `editor` app. Write the test first, then make it pass. For compiler changes especially, assert the expected `RtFunctionDesc` shape (what `codegen` produces) before writing the code that produces it. Only UI/glue code in the editor can skip TDD
- **Add many unit tests, but only for non-trivial logic**, especially in the `compiler` crate - arithmetic, branching, parsing, state machines, edge cases. See below for what to skip.
- **Test assertions**: prefer `assert!(result.is_err())` over `assert!(error.contains("specific text"))` - just check that an error occurred, don't over-specify the message
- **Test behavior, not implementation.** Before writing a test, ask: *what bug would this catch that I can't see by reading the function?* If you can't answer concretely, skip the test. A good test fails on a real bug and survives cosmetic refactors. Specifically:
  - **Skip tests for trivial wrappers.** One-line forwarders like `self.min.unwrap_or(0.0)`, `Self { width, height }` from a destructured tuple, derived `PartialEq` / `From`, or single-variant constructors like `new_ndi(id)` don't need tests. Reading the function tells you everything the test would.
  - **Skip tests that mirror `Default::default()`, `pub const ZERO`, or a constructor's struct literal.** Asserting back the exact field values written in the definition catches no bug — only blocks legitimate refactors.
  - **Don't assert on exact format strings.** `assert_eq!(label, "DELL - 3840x2160")` breaks when someone swaps `-` for `|` or changes spacing. Assert the meaningful parts are present (`label.contains("DELL")`, `label.contains("3840")`), not the whole rendered string. Same for user-facing names, log lines, and any "for display" output.
  - **Don't pin what a node expands into.** A composite's expansion is an implementation detail, so `assert_eq!(graph.nodes.len(), 3)` after `add_node` asserts a fact nobody depends on and that any improvement to the expansion breaks. Same for the count and ordering of an `RtFunctionDesc`'s operations, and for generated identifier spellings. Don't reach for a node's pin surface or output data type as the thing to assert instead - when the pins are struct fields, a test naming them just re-states the definition. What is worth asserting is that the graph **codegens** (that catches real wiring bugs: an unplugged pin, a type mismatch, a bind group nobody built) and what it **renders** (a snapshot test). When a test does need to reach a specific inner op, find it by kind (`operations.iter().find_map(|op| match op { OperationDesc::X(desc) => Some(desc), _ => None })`), never by index.
    - The exception on both counts is when the thing is *computed* rather than written down: a pin set **derived** from config is an algorithm, so `DtnFullscreenPass`'s pins (reflected from WGSL) and `DtnMathExpression`'s (parsed out of an expression string) are worth asserting - and so is a node count when avoiding a duplicate sub-node is the behavior under test.
  - **Do test:** edge cases (overflow, empty input, division by zero, boundary values), documented invariants (e.g. enum hash uses underlying int not index), real algorithms with pinned outputs (FNV-1a stability hashes) and error paths.

## Gotchas

Cross-cutting gotchas live here; subsystem-specific ones moved to the area deep-dive files listed at the top.

- **Variable IDs must be deterministic** - `VariableId` suffixes use `stable_hash_two_strings(isf_name, variable_NAME)` (FNV-1a). Do NOT use `rand::random()` or `DefaultHasher` - random IDs break project save/restore, and `DefaultHasher` is not stable across Rust versions. See `64-Project Save-Load.md`
