# Coollab 2.0

## Coding Guidelines

### Error handling
- **Never panic, even on programming errors** — use `debug_assert!` + `Result`. No `panic!()`, no `.unwrap()`, no `.expect()` on fallible operations. Exception: `todo!()` and `unimplemented!()` are fine for marking unfinished code paths. When `.unwrap()` is truly safe (e.g. `from_utf8` on known-ASCII data), always add a comment explaining why
- **Prefer `Result` over silent fallbacks** — don't use `unwrap_or(default)` when the fallback hides bugs
- Project has its own `Error` and `Result` types in `src/packages/utils/src/error.rs` — use those instead of `anyhow`

### Naming and style
- Avoid abbreviations (e.g. `encoder` not `enc`, `internal_variables` not `internal_vars`). In match arms use short but clear names (e.g. `data`/`meta` not `d`/`m`)
- Encode units in variable names when there's no dedicated type (e.g. `sample_rate_in_hertz` not `sample_rate`)
- Include the return type in getter names when the type isn't obvious (e.g. `time_in_seconds_f64()` not `time_in_seconds()`)
- Use dedicated Rust types for units when they exist (e.g. `std::time::Duration` not `f32` for durations)
- Prefer `i64` over `f32`/`f64` for time accumulation — floats lose precision, integers don't. Store nanoseconds as `i64`, convert to float only at boundaries (e.g. GPU uniforms)
- Never use unicode arrow `→` — always use ASCII `->`
- Use raw strings (`r"..."`) for multi-line string constants instead of `\n` escape sequences
- Don't put long string on several lines by escaping the line break
- Avoid intermediate variables like `let x = ctx.field;` — use `ctx.field` directly
- Use enums instead of bools for classification (e.g. `NodeKind::Cpu`/`NodeKind::Gpu` not `is_gpu() -> bool`)
- No default trait implementations for classification methods (e.g. `kind() -> NodeKind`): each implementor must explicitly specify
- Always list all enum variants explicitly in `match` — never use `_` catch-all, especially for `VariableData`/`VariableMetadata`, to get a compile error when adding a new variant

### Code organization
- Define helper functions below the functions that call them, not above — read top-down from high-level to low-level
- Don't delete existing TODO comments when refactoring, nor all the other comments. It's VERY IMPORTANT to preserve them as much as possible. Only remove TODO comments when we are done implementing them.
- Don't add obvious/redundant comments — trust the code to be readable. Section-level comments explaining big blocks are welcome (e.g. "Execute all nodes in topological order")
- Doc comments (`///`) describe *what* and *why*, not *how*. Implementation details go in regular comments (`//`) above the relevant code
- Always use `ImageSize` instead of separate `width`/`height` fields
- Hardcode constants when values don't need runtime configurability — use `const` at module level when there are multiple uses or when the name adds clarity that isn't obvious from context
- Prefer tuples over single-use wrapper structs for function return types
- Avoid implicit boolean proxies — don't use numeric comparisons like `count > 3` to mean "has custom X". Add an explicit boolean field
- Don't duplicate data across structs — if struct A produces struct B, don't copy fields to B that the caller can read from A directly
- Split into helper functions as soon as a given function becomes too big

### Rust-specific
- Prefer closures over free functions when the logic is only used in one place and benefits from capturing local state
- Prefer `create_buffer_init` over `create_buffer` + `write_buffer` for first-time GPU buffer creation
- Always use `TexturePool::acquire()` to get textures — never call `device.create_texture()` directly
- Pass by reference when possible — check if the callee accepts `&T` before cloning
- No unsafe or leaked memory for library workarounds — prefer simpler approaches (e.g. re-parse each frame) over `unsafe impl` or `Box::leak`
- Don't add redundant `new()` constructors that only call `default()` — just derive/implement `Default` and use `T::default()` directly
- Don't recreate shared resources in leaf functions — pass them as parameters from the owner (e.g. `&mut MipmapGenerator` threaded from `Runtime`)
- Use `ImageLibrary::get_flat_color()` for placeholder/fallback images (e.g. transparent 1x1) — don't create `ImageData` from scratch, the library caches them
- Use the `derivative` crate for `#[derive(Derivative)]` when you need per-field control over `Debug` or `Default` (e.g. ignoring a non-Debug field, setting a non-zero default). Available workspace-wide

### Error reporting
- **Compiler and Runtime must report all errors via `Result`** — never use `tracing`, `eprintln!`, or `println!` for error reporting. Errors must be machine-detectable so the test suite can catch them

### Testing
- **Add snapshot tests** when adding new compiler/runtime features or fixing rendering bugs
- **Run the test suite** (`cargo xtask run -p tests` from `src/`) after changes to `compiler` or `runtime` that could affect rendering output. Tests are slow, so prefer targeting specific files/folders (`--file Name` or `--folder dir`) when possible
- **Test assertions**: prefer `assert!(result.is_err())` over `assert!(error.contains("specific text"))` — just check that an error occurred, don't over-specify the message

### Package names
Cargo package names match directory names — no `coollab-` prefix:
- `compiler` (not `coollab-compiler`)
- `runtime` (not `coollab-runtime`)
- `runtime_desc`, `utils`, `variables`, `tests`

### Conventions
- Design docs go in `Design Docs/` at the repo root. Filename format: `N-Topic.md` where N is the next sequential number across the whole folder. The date goes at the top of the document as an italic line under the H1 title, not in the filename.
- Don't include filler words like "support", "implementation", "architecture", "refactoring" in design-doc names — name docs after the concrete thing worked on (e.g. `ISF Audio` not `ISF Audio Support`, `Switcher Node` not `Switcher Node Architecture`). Keep a suffix only when the prefix alone would be too generic (e.g. `UI Framework Evaluation` stays — `UI Framework` alone wouldn't say what the doc is for).
- A design doc captures **hard decisions** (alternatives considered, pros and cons, why we chose what we chose), **research** (investigation findings that informed or may yet inform a decision, even when no choice was made), and **things we learned** (gotchas, lessons, surprising behavior of tools/libraries discovered during development). It is NOT a listing of everything that was built or changed. Don't restate what the code does — that's what the code is for. If a section is a feature inventory rather than a decision record, research note, or learning, drop it.
- No TODOs or notes-for-later in design docs. Future work, ideas, and unfinished thoughts go in Obsidian (`Obsidian-Vault/`), not in design docs.

## Project Overview

Coollab is a node-based generative art software. Its goals are to be very easy and intuitive to use, yet very powerful.

V1 had a single node-based UI where each node corresponded to a small bit of shader code, generating one big shader. V2 generalizes this with multiple rendering passes, and also things executing on the CPU (some nodes will contain Lua/Python code instead of GLSL).

Detailed plans and ideas live in `Obsidian-Vault/Coollab/`. Read it for context, but never edit it.
The developer documentation is in `docs/Dev/Code Structure`, and many notes can be found in `Design Docs/` at the repo root.

## Architecture

### Directory Structure

- **`src/`** — the Cargo workspace containing all our apps and packages. Run cargo commands from the `src/` directory (or with `--manifest-path src/Cargo.toml`).
- **Use `cargo xtask <subcommand>` instead of plain `cargo <subcommand>`.** xtask is a tiny workspace member ([src/xtask](src/xtask)) that sets `FFMPEG_DIR` for Windows targets and unsets it for Linux/macOS targets (so `ffmpeg-sys-the-third` falls through to `pkg-config` on those platforms — `apt install libavformat-dev` / `brew install ffmpeg`). Cargo doesn't support target-conditional `[env]` in `.cargo/config.toml`, so xtask is the wrapper. Examples: `cargo xtask build -p tests`, `cargo xtask run -p editor-dioxus`. For IDE/rust-analyzer on Windows, set `FFMPEG_DIR=src/packages/ffmpeg-prebuilt` in your shell or rust-analyzer config so `cargo check`-on-save works without going through xtask.
- **`src-external/`** — external code with its own workspace(s) (e.g. our wgpu/naga fork), kept separate to avoid workspace conflicts

### Three Big Components

1. **UI** (`src/apps/editor`)
   - Lets users create graphs of nodes, layers, or other interfaces

2. **Compiler** (`src/packages/compiler`)
   - Takes the user-created representation and generates a simplified `RuntimeGraphDesc`
   - Does all the heavy-lifting: converting high-level user representations into simple Runtime operations
   - Decoupled from wgpu details

3. **Runtime** (`src/packages/runtime`)
   - Creates GPU objects, opens webcams, creates Python interpreter, etc.
   - Runs the RuntimeGraph created from RuntimeGraphDesc
   - Should be as simple as possible, "close to the metal"
   - Is a simple executor — UI preferences (e.g. device selection) belong to the UI layer, not the Runtime
   - Talks in terms of final GPU objects and concrete tasks
   - Future: will also run Lua/Python scripts, open webcams, play videos, etc.
   - **All low-level real-time rendering features belong here** (NDI output, GPU readback, etc.) so the Runtime crate is a single reusable package for all apps

### Editor architecture

The Dioxus editor is a `dioxus_desktop` app launched via `LaunchBuilder` with a `Config` that sets up a transparent child webview. Preview and OutputWindow each spawn their own render threads with dedicated `loop`s. Shared `Runtime` and `Blackboard` via separate `OnceLock<Arc<Mutex<...>>>` statics. **Lock ordering invariant: never hold Blackboard while blocking on Runtime.** The render threads briefly hold both (Runtime first, then Blackboard for `update_variables`), so acquiring them in the opposite order would deadlock. UI code should only lock Blackboard; if both are needed (e.g. `apply_to_runtime`), release Blackboard before acquiring Runtime. In async contexts (Dioxus `use_future`), always use `try_lock()` for Blackboard to avoid blocking the tokio runtime.

### Desc Pattern

Many objects have two versions:
- A `Desc` (descriptor) generated by the Compiler, without coupling to wgpu
- The actual object created by the Runtime from the descriptor
- Example: `BindGroupDesc` -> `BindGroup`

## Code Quality

- Code quality is a top priority. Feel free to modify all the existing code if it allows you to do what you need to do in a nicer way. Don't feel forced to work around existing code.
- Prefer simplicity over abstraction: avoid convoluted systems that new developers would struggle to understand
- **We maintain our own fork of naga** (in `src-external/`). Don't hesitate to fix issues directly in naga rather than coding workarounds on our side — a proper fix upstream in our fork is better than a hack in Coollab code

## Gotchas

- **naga::FastHashMap** — naga uses its own HashMap type, must use `naga::FastHashMap` for naga API params (not `std::HashMap`)
- **PingPongTexture ordering** — bind groups must be created BEFORE `acquire_for_write_and_swap_textures()`
- **Bind group limit is 8** (wgpu hard cap). Currently solved by packing into 2 groups (shared + per-pass)
- **`bytes[i] as char` corrupts non-ASCII** — byte-level text functions (`replace_keyword`, `expand_single_pattern`) use this pattern. It doubles non-ASCII bytes per pass, causing exponential growth. GLSL comments are stripped early to prevent this (see `26-Early Comment Stripping.md`)
- **wgpu doesn't return errors from GPU resource creation** — `create_render_pipeline()`, `create_shader_module()`, etc. return "invalid" objects on failure and report errors asynchronously. Use `push_error_scope()` / `pop_error_scope()` to catch them (see `make_render_pipeline()` and `27-Wgpu Error Handling.md`)
- **`create_buffer_init` panics on device loss** — `create_buffer_init` internally uses `mapped_at_creation: true` + `get_mapped_range_mut()`, which panics synchronously if the buffer is invalid (e.g. after device loss). The device loss check in `render()` prevents this in normal flow. If you need a panic-free alternative, use `create_buffer(mapped_at_creation: false)` + `queue.write_buffer()` which routes errors to the uncaptured handler instead (at the cost of an extra staging copy). For large buffers where zero-copy matters, you'd need `create_buffer(mapped_at_creation: true)` with an error scope + device loss check before calling `get_mapped_range_mut()`
- **Mipmap contract** — any texture with `mip_level_count > 1` must have mipmaps regenerated after every write. Currently 2 call sites: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`. If you add a new write path, add `generate_mipmaps()` there too (see `24-Mipmap Generation and LOD Bias.md`)
- **winit `request_redraw()` ignored for unfocused windows on Windows** — render directly from `about_to_wait()` instead. See `49-Wrapping Shell.md`
- **Dioxus hooks only work inside `#[component]` functions** — calling `use_signal`, `use_future`, etc. in a plain `fn() -> Element` causes an immediate panic. If you need state in a helper function, either convert it to a `#[component]` or lift the state to the parent component and pass it as a parameter
- **Variable IDs must be deterministic** — `VariableId` suffixes use `stable_hash_two_strings(isf_name, variable_NAME)` (FNV-1a). Do NOT use `rand::random()` or `DefaultHasher` — random IDs break project save/restore, and `DefaultHasher` is not stable across Rust versions. See `66-Project Save-Load.md`
- **`apply_to_runtime()` clears blackboard variables** — it calls `clear_non_system_variables()` then registers defaults. Any saved variable values must be restored *after* `apply_to_runtime()`, not before. See `66-Project Save-Load.md`
- **ffmpeg EAGAIN matching** — `ffmpeg::Error::Other { errno }` stores the **positive** POSIX error code (the wrapper calls `AVUNERROR` internally). Match against `libc::EAGAIN`, NOT `AVERROR(EAGAIN)`.
- **CPU-only nodes need GPU upload for presentation** — nodes like `RtnVideoPlayer` produce CPU-only `ImageData`. The render loop must call `Runtime::as_gpu_texture()` before blitting to the surface. See `68-Video Playback Node.md`
