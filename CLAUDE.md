# Coollab 2.0

## Coding Guidelines

### Error handling
- **Never panic, even on programming errors** - use `debug_assert!` + `Result`. No `panic!()`, no `.unwrap()`, no `.expect()` on fallible operations. Exception: `todo!()` and `unimplemented!()` are fine for marking unfinished code paths. When `.unwrap()` is truly safe (e.g. `from_utf8` on known-ASCII data), always add an inline comment to the right of the call in the form `// unwrap() is safe: <reason>`
- **Prefer `Result` over silent fallbacks** - don't use `unwrap_or(default)` when the fallback hides bugs
- Project has its own `Error` and `Result` types in `src/packages/utils/src/error.rs` - use those instead of `anyhow`

### Naming and style
- Avoid abbreviations (e.g. `encoder` not `enc`, `internal_variables` not `internal_vars`). In match arms use short but clear names (e.g. `data`/`meta` not `d`/`m`)
- Closure parameters: prefer a descriptive name (`predicate`, `compare`, `transform`, `keep`, ...) when the role is specific. When it isn't, use `callback` rather than the conventional short `f` - readability wins over the stdlib convention
- Encode units in variable names when there's no dedicated type (e.g. `sample_rate_in_hertz` not `sample_rate`)
- Include the return type in getter names when the type isn't obvious (e.g. `time_in_seconds_f64()` not `time_in_seconds()`)
- Use dedicated Rust types for units when they exist (e.g. `std::time::Duration` not `f32` for durations)
- Prefer `i64` over `f32`/`f64` for time accumulation - floats lose precision, integers don't. Store nanoseconds as `i64`, convert to float only at boundaries (e.g. GPU uniforms)
- Stick to basic ASCII - use `-` not `–`/`—` (en/em dash), `->` not `→`
- Use raw strings (`r"..."`) for multi-line string constants instead of `\n` escape sequences
- Don't put long string on several lines by escaping the line break
- Avoid intermediate variables like `let x = ctx.field;` - use `ctx.field` directly
- Use enums instead of bools for classification (e.g. `NodeKind::Cpu`/`NodeKind::Gpu` not `is_gpu() -> bool`)
- No default trait implementations for classification methods (e.g. `kind() -> NodeKind`): each implementor must explicitly specify
- Always list all enum variants explicitly in `match` - never use `_` catch-all, especially for `VariableData`/`VariableMetadata`, to get a compile error when adding a new variant
- Use explicit `impl Default` when each field's default value is a design choice worth seeing in the code - e.g. `is_paused: false` documents that "starts unpaused" was deliberate, not just `bool::default()`. Typical fits: settings, configuration, metadata, behavior-tuning structs. Add `#[allow(clippy::derivable_impls)]` to silence the clippy warning. `#[derive(Default)]` for internal state where field defaults are uninteresting: caches, registries, accumulators (`HashMap::new()`, `Vec::new()`, `None`, `0`), builders filled incrementally, tuple structs.

### Code organization
- Define helper functions below the functions that call them, not above - read top-down from high-level to low-level
- Don't delete existing TODO comments when refactoring, nor all the other comments. It's VERY IMPORTANT to preserve them as much as possible. Only remove TODO comments when we are done implementing them.
- TODOs/HACKs tied to a specific line or block of code go as `// TODO` or `// HACK` comments inline; larger ideas, future work, or open questions not tied to one spot go in `Obsidian-Vault/Coollab/` via `/obsidian-note`
- Tag TODO/HACK comments with their topic: `// TODO(Audio)`, `// HACK(Compiler)`. Lets you grep all TODOs for a topic when working on it
- Don't add obvious/redundant comments - trust the code to be readable. Section-level comments explaining big blocks are welcome (e.g. "Execute all nodes in topological order")
- Doc comments (`///`) describe *what* and *why*, not *how*. Implementation details go in regular comments (`//`) above the relevant code
- **Write `///` doc comments on every `pub` item in a library crate** (types, traits, functions, methods) unless the name plus signature fully self-documents (a reader can understand the contract from name + types alone). This overrides the global "default to no comments" rule for public APIs in library crates. Doc comments describe contracts callers can rely on, not implementation. Private items only get doc comments when the *why* is non-obvious.
- **Each crate's entry point gets a `//!` block** (`lib.rs` for libraries, `main.rs` for apps) with one paragraph of orientation: what the crate or app is for, the main entry point or pattern, optional pointer to a relevant Post-Mortem.
- Comment placement: a comment explaining *why* a specific line is the way it is (an annotation on that line) goes to the right of it. A comment explaining *what* the following code does (introducing a block) goes on its own line above.
- Always use `ImageSize` instead of separate `width`/`height` fields
- Hardcode constants when values don't need runtime configurability - use `const` at module level when there are multiple uses or when the name adds clarity that isn't obvious from context
- Prefer tuples over single-use wrapper structs for function return types
- Avoid implicit boolean proxies - don't use numeric comparisons like `count > 3` to mean "has custom X". Add an explicit boolean field
- Don't duplicate data across structs - if struct A produces struct B, don't copy fields to B that the caller can read from A directly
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
- **Run the test suite** (`cargo xtask run -p tests` from `src/`) after changes to `compiler` or `runtime` that could affect rendering output. Tests are slow, so prefer targeting specific files/folders (`--file Name` or `--folder dir`) when possible
- **Test assertions**: prefer `assert!(result.is_err())` over `assert!(error.contains("specific text"))` - just check that an error occurred, don't over-specify the message

### Package names
Cargo package names match directory names - no `coollab-` prefix:
- `compiler` (not `coollab-compiler`)
- `runtime` (not `coollab-runtime`)
- `runtime_desc`, `utils`, `variables`, `tests`

### Dependencies
- **Declare external dependency versions in the workspace `Cargo.toml`** (`[workspace.dependencies]`) and reference them from package `Cargo.toml` via `{workspace = true}`. Single source of truth, prevents version fragmentation across crates, one-line bumps
- **Use the latest version when adding a new dependency** - check crates.io first, e.g. `cargo search <crate> --limit 1`

### Conventions
- The Obsidian vault (`Obsidian-Vault/Coollab/`) is read-only outside the `/obsidian-note` and `/todos-cleanup` commands. Don't edit it directly.
- `Obsidian-Vault/Submissions/` holds residency / call-for-projects submissions. `Communale-2026/` is a working template (HTML + CSS + `puppeteer-core` PDF export script). Copy that folder as a starting point for a new submission.
- After implementing a plan, run `/end-session-recap` (or at minimum offer it as a one-line suggestion). Most sessions produce something worth capturing — a learning, a gotcha, a post-mortem, a vault note, a TODO cleanup — so the default is to recap. Skip only for trivial work with nothing to dispatch (a one-line typo fix, a rename with no surprises).

## Project Overview

Coollab is a node-based generative art software. Its goals are to be very easy and intuitive to use, yet very powerful.

V1 had a single node-based UI where each node corresponded to a small bit of shader code, generating one big shader. V2 generalizes this with multiple rendering passes, and also things executing on the CPU (some nodes will contain Lua/Python code instead of GLSL).

Plans, ideas, TODOs, and research live in `Obsidian-Vault/Coollab/`. Read it freely for context.
Developer documentation is co-located with the code: crate-level overviews go in `//!` blocks at the top of each crate's `lib.rs`, per-subsystem deep dives (when not a Rust crate) go in a `README.md` next to the code. Post-mortems for hard decisions live in `Post-Mortems/` at the repo root.

## Architecture

### Directory Structure

- **`src/`** - the Cargo workspace containing all our apps and packages. Run cargo commands from the `src/` directory (or with `--manifest-path src/Cargo.toml`).
- **Use `cargo xtask <subcommand>` instead of plain `cargo <subcommand>`.** xtask ([src/xtask](src/xtask)) sets `FFMPEG_DIR` conditionally so `ffmpeg-sys-the-third` builds on every platform. Examples: `cargo xtask build -p tests`, `cargo xtask run -p editor-dioxus`. If your platform's FFmpeg setup is missing, `ffmpeg-prebuilt`'s build script prints the exact install command (or, on Windows, the PowerShell line to skip xtask entirely). Background in [Post-Mortems/68-xtask Build Wrapper.md](Post-Mortems/68-xtask%20Build%20Wrapper.md).
- **`src-external/`** - external code with its own workspace(s) (e.g. our wgpu/naga fork), kept separate to avoid workspace conflicts

### Three Big Components

1. **UI** (`src/apps/editor`)
   - Lets users create graphs of nodes, layers, or other interfaces
   - **`editor` (egui/winit) is the active UI package.** `editor-dioxus` is **deprecated** - kept around for reference only. New UI work goes in `editor`; do not add features to `editor-dioxus`
   - **Keep the editor package as thin as possible** - it should contain UI code only (widgets, layout, event handlers, view state). Core logic belongs in `compiler`, `runtime`, or a shared package (e.g. `utils`, `variables`). This keeps logic reusable across other apps (MapGyver, Chataigne, future tools) and testable without spinning up a UI

2. **Compiler** (`src/packages/compiler`)
   - Takes the user-created representation and generates a simplified `RuntimeGraphDesc`
   - Does all the heavy-lifting: converting high-level user representations into simple Runtime operations
   - Decoupled from wgpu details

3. **Runtime** (`src/packages/runtime`)
   - Creates GPU objects, opens webcams, creates Python interpreter, etc.
   - Runs the RuntimeGraph created from RuntimeGraphDesc
   - Should be as simple as possible, "close to the metal"
   - Is a simple executor - UI preferences (e.g. device selection) belong to the UI layer, not the Runtime
   - Talks in terms of final GPU objects and concrete tasks
   - Future: will also run Lua/Python scripts, open webcams, play videos, etc.
   - **All low-level real-time rendering features belong here** (NDI output, GPU readback, etc.) so the Runtime crate is a single reusable package for all apps

### Desc Pattern

Many objects have two versions:
- A `Desc` (descriptor) generated by the Compiler, without coupling to wgpu
- The actual object created by the Runtime from the descriptor
- Example: `BindGroupDesc` -> `BindGroup`

## Code Quality

- Code quality is a top priority. Feel free to modify all the existing code if it allows you to do what you need to do in a nicer way. Don't feel forced to work around existing code.
- Prefer simplicity over abstraction: avoid convoluted systems that new developers would struggle to understand
- **`src-external/` forks (e.g. naga, egui-snarl)**: edit them directly only for *deep problems* that can't be properly fixed without touching the fork (the alternative would be an ugly workaround on our side). For *minor issues* like deprecation warnings or clippy lints, leave them alone - wait for upstream to fix them so we can pull updates without merge pain

## Gotchas

- **naga::FastHashMap** - naga uses its own HashMap type, must use `naga::FastHashMap` for naga API params (not `std::HashMap`)
- **PingPongTexture ordering** - bind groups must be created BEFORE `acquire_for_write_and_swap_textures()`
- **Bind group limit is 8** (wgpu hard cap). Currently solved by packing into 2 groups (shared + per-pass)
- **`bytes[i] as char` corrupts non-ASCII** - byte-level text functions (`replace_keyword`, `expand_single_pattern`) use this pattern. It doubles non-ASCII bytes per pass, causing exponential growth. GLSL comments are stripped early to prevent this (see `26-Early Comment Stripping.md`)
- **wgpu doesn't return errors from GPU resource creation** - `create_render_pipeline()`, `create_shader_module()`, etc. return "invalid" objects on failure and report errors asynchronously. Use `push_error_scope()` / `pop_error_scope()` to catch them (see `make_render_pipeline()` and `27-Wgpu Error Handling.md`)
- **`create_buffer_init` panics on device loss** - `create_buffer_init` internally uses `mapped_at_creation: true` + `get_mapped_range_mut()`, which panics synchronously if the buffer is invalid (e.g. after device loss). The device loss check in `render()` prevents this in normal flow. If you need a panic-free alternative, use `create_buffer(mapped_at_creation: false)` + `queue.write_buffer()` which routes errors to the uncaptured handler instead (at the cost of an extra staging copy). For large buffers where zero-copy matters, you'd need `create_buffer(mapped_at_creation: true)` with an error scope + device loss check before calling `get_mapped_range_mut()`
- **Mipmap contract** - any texture with `mip_level_count > 1` must have mipmaps regenerated after every write. Currently 2 call sites: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`. If you add a new write path, add `generate_mipmaps()` there too (see `24-Mipmap Generation and LOD Bias.md`)
- **winit `request_redraw()` ignored for unfocused windows on Windows** - render directly from `about_to_wait()` instead. See `48-Wrapping Shell.md`
- **Variable IDs must be deterministic** - `VariableId` suffixes use `stable_hash_two_strings(isf_name, variable_NAME)` (FNV-1a). Do NOT use `rand::random()` or `DefaultHasher` - random IDs break project save/restore, and `DefaultHasher` is not stable across Rust versions. See `64-Project Save-Load.md`
- **ffmpeg EAGAIN matching** - `ffmpeg::Error::Other { errno }` stores the **positive** POSIX error code (the wrapper calls `AVUNERROR` internally). Match against `libc::EAGAIN`, NOT `AVERROR(EAGAIN)`.
- **CPU-only nodes need GPU upload for presentation** - nodes like `RtnVideoPlayer` produce CPU-only `ImageData`. The render loop must call `Runtime::as_gpu_texture()` before blitting to the surface. See `66-Video Playback Node.md`
- **Y-coordinate convention** - Y-flip is split across vertex shader / `gl_FragCoord` / sampling functions / imported images / output blit. Adding another flip is almost always wrong - consult `Post-Mortems/18-ISF Y-Flip Fix for Ping-Pong Textures.md` first
- **Version caching contract** - every `RuntimeNode::version()` must hash ALL inputs (dependency versions, variable hashes, render_size). Forgetting an input means stale cached output. See `Post-Mortems/5-Node Output Caching.md`
- **Lock ordering** - in `render_loop.rs`, acquire Runtime first, then Blackboard, and only hold Blackboard long enough to clone a snapshot for `render()`. Never hold Blackboard while blocking on Runtime. See `Post-Mortems/60-Lock Contention and Image Preloading.md`
- **Surface color space** - `TextureBlitter::blit()`'s `src_is_srgb` parameter chooses between two fragment entry points. Surface format is picked by `prefer_non_srgb_surface_format()` to avoid the conversion. See `Post-Mortems/59-Surface Color Space Handling.md`
- **Command encoder batching** - consecutive GPU nodes share one `wgpu::CommandEncoder`. Flushed only when a CPU node depends on a GPU node's output, or at end-of-frame. CPU/GPU `kind()` drives the decision
