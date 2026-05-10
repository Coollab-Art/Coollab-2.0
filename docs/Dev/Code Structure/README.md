# Code Structure

## Workspace Layout

```
Coollab-2.0/
  src/
    apps/
      editor/              # Tauri + Svelte editor (legacy, being replaced)
      editor-dioxus/       # Dioxus Native (Blitz) editor (active development)
      node-graph-prototype/ # Dioxus Desktop (webview) + wgpu node graph prototype
    packages/
      compiler/        # Converts: high-level representations -> RuntimeGraphDesc
      runtime/         # Executes RuntimeGraph on the GPU (and later CPU)
      runtime_desc/    # GPU-agnostic descriptors (Compiler -> Runtime bridge)
      utils/           # Shared utilities (Error, Result, Id, Rect, etc.)
      variables/       # Variable type system + Blackboard
  docs/
  Obsidian-Vault/      # Detailed plans and ideas (read-only submodule)
```

All crates are declared as workspace members in the root `Cargo.toml`, which also pins shared dependency versions.

## The Three Big Components

### Compiler (`src-packages/compiler`)

Takes user-created representations and generates a simplified `RuntimeGraphDesc`. Does all the heavy-lifting: parsing shader metadata, generating GLSL, resolving variables, building the dependency graph between nodes, etc.

Currently the compiler handles ISF (Interactive Shader Format) shaders. It parses the ISF JSON header to extract parameters and inputs, generates the corresponding GLSL code (both vertex and fragment), converts it to Naga modules (GPU-agnostic IR), and wraps everything into descriptors the Runtime can consume. Multipass ISF shaders (with `PASSES` metadata) are compiled into one `RtnRenderPass` per pass, with PASSINDEX hardcoded via `#define` for dead code elimination. Persistent buffers generate `PingPongTexture` resources. Optional custom vertex shaders (`.vs` files) are supported.

### Runtime (`src-packages/runtime`)

Receives a `RuntimeGraphDesc` and brings it to life. It creates actual GPU objects (wgpu pipelines, textures, bind groups), builds a DAG of `RuntimeNode`s, and executes them in topological order every frame.

The Runtime should stay as simple as possible - "close to the metal". It doesn't know about ISF, user-facing node types, or high-level concepts. It only knows about concrete tasks: "run this shader", "load this image", "bind this texture to slot 3".

The `render_loop` module provides a reusable `RenderLoop` that spawns a render thread for any wgpu surface (output windows, preview, etc.). It handles rendering, surface presentation, attach/detach for texture reuse, letterboxing, and optional transparent clear. Configured via `RenderLoopConfig`. See `64-Output System.md`.

The `ndi` module provides NDI (Network Device Interface) output via dynamic loading of the NDI runtime DLL. No SDK needed at build time - the DLL is discovered at runtime by searching known install locations, with a manual path fallback in the UI. `ImageData` supports async pipelined GPU readback via `submit_readback()` / `PendingReadback`, enabling the NDI thread to send frame N-1 while submitting readback for frame N. See `65-NDI Output.md`.

In the future the Runtime will also run Lua/Python scripts, open webcams, etc.

Video playback is supported via `RtnVideoPlayer`, which uses `ffmpeg-the-third` (Rust FFmpeg bindings; imported as `ffmpeg` via a Cargo rename) to decode video files frame-by-frame. Pre-built FFmpeg shared DLLs live in the `ffmpeg-prebuilt` crate (`src/packages/ffmpeg-prebuilt/`) and are **Windows-only**; on Linux/macOS, `ffmpeg-sys-the-third` falls through to `pkg-config` (system FFmpeg via `apt install libavformat-dev` / `brew install ffmpeg`). Use `cargo xtask <subcommand>` (wrapper at [src/xtask/](src/xtask/)) instead of plain `cargo` - xtask sets `FFMPEG_DIR` for Windows targets and unsets it elsewhere, working around cargo's lack of target-conditional `[env]`. See `68-Video Playback Node.md`.

### Editor-Dioxus (`src/apps/editor-dioxus`) - active development

A Dioxus Native (Blitz) desktop app. Everything is Rust - no IPC, no serialization, no type duplication. Uses a **wrapping shell** architecture (see `49-Wrapping Shell.md` and `48-Multi-Window.md`):

- `main.rs` - Sets up tracing, tokio runtime, winit event loop, Dioxus VirtualDom+Document, creates `CoollabApp`, runs event loop. Requests `FLOAT32_FILTERABLE` from Vello's renderer for ISF shader compatibility
- `shell.rs` - `CoollabApp` wrapping `DioxusNativeApplication` + output windows. Routes window events by ID: output windows get direct dispatch, everything else goes to Dioxus/Blitz. Output window infrastructure is kept for future projector support but no output window is created at startup
- `output_window.rs` - Raw wgpu window with surface + `TextureBlitter`. Renders directly from `about_to_wait()` (not `request_redraw()`, which is ignored for unfocused windows on Windows). Currently unused but kept for future projector outputs
- `preview.rs` - Embeds the shader preview inside the Dioxus UI via Blitz's `CustomPaintSource` API. A `PreviewPaintSource` implements `CustomPaintSource`: creates the `Runtime` in `resume()` using Vello's wgpu device (shared device), renders each frame by blitting the runtime output to a Vello-registered texture. Double-buffered to avoid read/write conflicts. See `50-Embedded Preview.md`
- `blackboard.rs` - Variable editor panel. Reads from a separate `BLACKBOARD` static (not the Runtime). Pattern-matches on `VariableData` variants to render per-type widgets. Uses a frame ticker hack for reactivity (temporary - see `51-Blackboard UI.md`)
- `hot_reload.rs` - Watches `res/Nodes/` for changes, reloads nodes library into a Dioxus `Signal`
- `nodes_menu.rs` - Node browser UI with tab/category/node hierarchy
- `message_console.rs` - Displays compilation errors and messages

State is shared via globals: `RUNTIME`, `BLACKBOARD`, `MIDI_MANAGER`, and `MIDI_LEARN` (all `OnceLock<Arc<Mutex<...>>>`). MidiManager has its own lock independent of Runtime to avoid contention with the render thread. Lock ordering invariant: never hold Blackboard while blocking on Runtime. Render threads clone the Blackboard snapshot before rendering (holds the lock for microseconds). In async contexts (`use_future`), always use `try_lock()` for Blackboard. See `62-Lock Contention and Image Preloading.md`, `55-Variable System Refactor.md` and `60-MIDI Controller.md`.

### Editor - Dioxus Desktop (`src/apps/editor`)

A Dioxus Desktop 0.7 (webview) app with the node graph UI, Switcher, and wgpu preview. Uses HTML/CSS/SVG for the node graph and raw wgpu for shader preview.

**wgpu integration** (see `54-wgpu Integration in Dioxus Desktop.md`):

- Uses Dioxus 0.7's `Config::with_custom_event_handler()` to manage raw wgpu windows alongside the webview on the same tao event loop
- All windows share a single wgpu instance, adapter, device, and `Runtime`
- `Config::with_as_child_window()` + transparent background enables the "tauri trick": wgpu renders behind the webview, transparent CSS areas show through

**Key files:**

- `main.rs` - Creates shared GPU resources, loads saved project, configures Dioxus, holds `SwitcherState` signal, renders the node graph canvas with the Switcher widget. Manages output window lifecycle via reconciliation (comparing `OUTPUT_CONFIGS` vs live windows). Global statics include `RUNTIME`, `BLACKBOARD`, `GRAPH`, `SCENE_PATHS`, `SAVED_BLACKBOARD`, `OUTPUT_CONFIGS`, etc.
- `output_window.rs` - Thin tao wrapper for output windows: borderless, drag-from-anywhere, double-click fullscreen. Delegates rendering to `runtime::render_loop::RenderLoop`
- `preview.rs` - wgpu surface on the Dioxus window (behind the transparent webview). Delegates rendering to `runtime::render_loop::RenderLoop` with a viewport size closure. Can attach to an output's last frame to avoid re-rendering
- `ndi_output.rs` - NDI output manager: spawns a dedicated render thread with pipelined GPU readback. Parallel to `OutputWindow` but without a wgpu surface - renders, reads back to CPU, and sends via NDI. Frame pacing is timer-based (no VSync). See `65-NDI Output.md`
- `output_settings.rs` - Dioxus UI panel for managing outputs: add/remove, type selector (Window/Screen/NDI), per-kind settings. NDI shows runtime detection status with install links and manual path input fallback
- `graph.rs`, `node_component.rs`, `connections.rs` - Node graph UI (HTML/CSS/SVG)
- `switcher_state.rs` - Editor-side Switcher state: maps UI "scenes" to runtime "subgraphs", builds `RuntimeGraphDesc` with a single Switcher node, registers variables in the Blackboard. Each scene stores its `node_path` for project save/restore
- `switcher_component.rs` - Dioxus UI for the Switcher: horizontal row of scene cards, active scene highlight, "+" button popup with NodesMenu. Right-click context menu for MIDI Learn
- `nodes_menu.rs` - Node browser UI with tab/category/node hierarchy and a "Video" tab for opening video files via `rfd` file picker. Exposes `compile_node()` for ISF compilation, `compile_node_from_path()` for recompilation from saved paths, `create_video_node()` for video scenes, and `on_node_selected` callback. Used inside the Switcher's "+" popup. See `68-Video Playback Node.md`
- `project_file.rs` - Project save/load: serializes scene paths, blackboard, and output configs to a single JSON5 file next to the executable. Auto-saves on close (`CloseRequested`), auto-loads on startup. Video scenes are stored with a `"video:{path}"` prefix in `scene_paths`. See `66-Project Save-Load.md` and `68-Video Playback Node.md`
- `midi_mappings.rs` - MIDI learn state machine and learn completion logic
- `midi_settings.rs` - MIDI status panel: port count, learn indicator, mapping list

See `56-Switcher Node.md`, `60-MIDI Controller.md`, `64-Output System.md`, and `65-NDI Output.md` for design decisions.

### Editor (`src/apps/editor`) - legacy, being replaced

A Tauri desktop app with a Svelte 5 + TypeScript frontend. The frontend handles the node menu, variable widgets, preview canvas, and message console. The Tauri backend owns the `Runtime` and the `Compiler`, and bridges them together.

Communication between frontend and backend uses Tauri's IPC: **commands** (frontend calls backend) and **events** (backend pushes to frontend).

## Supporting Packages

- **runtime_desc** - GPU-agnostic descriptors that bridge Compiler and Runtime (see "The Desc Pattern" below). Also contains output configuration types (`OutputConfig`, `OutputKind`, `MonitorId`, etc.) shared across apps.
- **variables** - the `Variable` type system and `Blackboard`. `Variable` is an enum that pairs data and metadata by construction (e.g. `Variable::Float(FloatData, FloatMetadata)`) -- impossible to mismatch types. Types include Float, Int, Enum, Bool, Event, Vec2, Vec4, Color, Date, Time, and FrameIndex. `Time` and `FrameIndex` are auto-updating types: the runtime increments them each frame based on their metadata (speed, timestep, pause state). Time stores `i64` nanoseconds for precision, converting to `f32` only at the GPU boundary. Each ISF gets its own Time and FrameIndex variables (not global). See `67-Time and FrameIndex Variable Types.md`. `NamedVariable` wraps a `Variable` + display name for Blackboard storage. `VariableData` and `VariableMetadata` are separate enums for code that only needs one half (e.g. `MidiAction::SetValue` stores `VariableData`). `VariableDataRef`/`VariableDataMutRef` borrow from a `Variable` for code that needs just the data view. The `Blackboard` stores `NamedVariable`s and implements the `VariableStore` trait. `Blackboard::restore_values_from()` overwrites matching variable values from a saved snapshot (used by project load, see `66-Project Save-Load.md`). Variables are identified by `VariableId` (owned) / `VariableIdRef` (borrowed, zero-cost from `&str`). Variable IDs use a deterministic FNV-1a hash suffix (not random) so they are stable across recompilations. Enum possible values live in `EnumMetadata`, not `EnumData` (which only stores the index). See `55-Variable System Refactor.md` and `60-MIDI Controller.md`.
- **utils** - shared types used across the whole project: custom `Error`/`Result`, `Id`, `Rect`, `ImageSize`, file watchers.

## The Desc Pattern

Many objects have two versions: a **descriptor** (data-only, GPU-agnostic) generated by the Compiler, and the **actual object** created by the Runtime from that descriptor.

For example `BindGroupDesc` describes *what* resources a shader needs (a 2D texture at slot 0, a uniform buffer at slot 1). The Runtime reads this and creates the actual wgpu `BindGroup` with real GPU handles.

This pattern decouples the Compiler from any GPU API - it only ever produces plain data structs.

## Data Flow

### Startup

1. Tauri launches, `app_setup` initializes logging and creates the `Runtime` (wgpu device, surface, etc.)
2. The `NodesLibrary` is loaded (and hot-reloaded on file changes)
3. The Svelte frontend loads and calls `on_frontend_ready`, which sends the node library and initial variable state to the UI

### When the user adds a scene to the Switcher

1. User clicks "+" on the Switcher widget, which opens a NodesMenu popup
2. User picks a node - `compile_node()` compiles the ISF into a `RuntimeGraphDesc` (which includes its `output_node_id` and variable definitions)
3. `SwitcherState::add_scene()` stores the compiled graph desc and variables
4. `SwitcherState::apply_to_runtime()` rebuilds the top-level `RuntimeGraphDesc` containing a single `RuntimeNodeDesc::Switcher` with all scene graph descs as subgraphs, registers variables in the Blackboard, and calls `Runtime::set_runtime_graph()`
5. Clicking a scene card updates the Int variable in the Blackboard, which the `RtnSwitcher` reads each frame to select the active subgraph

### Online Shader Browser

The editor can browse ISF shaders from the Vidvox/ISF-Files GitHub repository. The `github_isf` module (in `editor/src-tauri/src/github_isf.rs`) fetches the repo's file tree via the GitHub API, caches it in memory, and downloads individual shader content from `raw.githubusercontent.com` on demand.

Three Tauri commands support this:
- `fetch_online_shaders` -- streams the shader list to the frontend via `online_shaders_batch` events (one batch per source/page), emits `online_shaders_done` when complete. The `OnlineShaderIndex` cache is initialized immediately and updated incrementally so shaders are clickable as soon as they appear
- `select_online_node` -- fetches shader content, downloads any IMPORTED images to a temp directory, compiles and runs in-memory
- `copy_online_node_to_local` -- downloads shader files (`.fs`, `.vs`, imported images) to `res/Nodes/Online/Online/` where foldwatch auto-discovers them

The `compile_isf` function accepts `Option<&Path>` for the node folder, `Option<&str>` for vertex shader code, and a `&Path` fallback image. This allows remote shaders to compile without a local disk path -- vertex shader code is passed directly, and image inputs fall back to the test pattern.

See `19-Online ISF Shader Browser.md` for the full design rationale.

### Every frame

1. `Runtime::update()` runs
2. For each node in topological order, the Runtime checks `version()` against the cached version - if unchanged, the node is skipped
3. Nodes that execute receive an `ExecutionContext` with access to GPU resources, upstream node outputs, and the variable store
4. Each node produces a `RuntimeData` (currently a GPU texture) that downstream nodes can consume
5. The final output is presented to the window

## RuntimeGraph Execution

The `RuntimeGraph` is a petgraph `DiGraph<Box<dyn RuntimeNode>, ()>`. Each node implements the `RuntimeNode` trait:

The `RuntimeNode` trait requires `label()`, `execute()`, `kind()` (Cpu or Gpu), and `version()`. Optional methods include `preload()` for image preloading and `on_before_frame()` for pre-frame logic with mutable variable access (used by `RtnSwitcher` to detect scene changes and reset Time/FrameIndex variables).

`label()` returns a human-readable name for debugging, error messages, and GPU resource labeling. Each node stores a `String` built from a type-based default (e.g. `"RenderPass"`, `"LoadImage (file.png)"`) plus an optional desc-provided label. The runtime wraps execute errors with the label: `Operation "{label}" failed: {error}`.

`execute()` returns `Result` so nodes can propagate errors via `?` instead of panicking.

### Graph Construction

When `set_runtime_graph()` is called:
1. Each `RuntimeNodeDesc` is converted into a concrete `RuntimeNode` via `create_runtime_node()` (e.g. `RtnRenderPass`, `RtnLoadImage`, `RtnVideoPlayer`, `RtnUniformBuffer`, `RtnResize`, `RtnSwitcher`, `RtnAudioInput`, `RtnFFT`, `RtnPerChannel`)
2. `RuntimeNodeDesc::nodes_we_depend_on()` extracts edges from the descriptors (by inspecting bind groups for references to other nodes, and uniform sources for references to other nodes)
3. `petgraph::algo::toposort()` computes the execution order and detects cycles

### Execution Loop

`Runtime::update()` iterates over the precomputed topological order. Node outputs are cached across frames in `node_caches: HashMap<NodeIndex, NodeOutput>` (where `NodeOutput` = `RuntimeData` + `version: u64`).

The execution order is cloned before the loop to release the immutable borrow on `self.graph`, which is needed because `execute(&mut self)` requires mutable access to the node. Each iteration has two phases:

**Phase 1 - Immutable reads** (scoped block, borrows `self.graph` immutably):
1. Build a `VersionContext` and call `node.version(&ctx)`. Compare the result against the cached version:
   - `NeverChanges` with existing cache -> skip
   - `DependsOn(v)` where `v == cached.version` -> skip
   - `AlwaysChanges`, or no cache, or version mismatch -> execute
2. Read the node's `kind()` and check if a flush is needed

**Phase 2 - Mutable execution** (after immutable borrows are dropped):
1. **Encoder management** (only if executing): check the node's `kind()`:
   - **CPU node depending on GPU results**: flush the current command encoder
   - **GPU node with no encoder**: create a new `wgpu::CommandEncoder`
2. Use `graph.node_mut_with_id_map()` (split borrow) to get `&mut node` and `&id_to_index` from disjoint struct fields
3. Build an `ExecutionContext` and call `node.execute(&mut ctx)`
4. Store the `NodeOutput` in `node_caches` (in-place)

After the loop: flush any remaining GPU work, then present outputs to each registered output.

See `6-Uniform Buffer as RuntimeNode.md` for why `execute` takes `&mut self` and the borrow checker solution.

### GPU Error Handling

wgpu functions like `create_render_pipeline()` and `create_shader_module()` don't return `Result` - they return potentially "invalid" objects and report errors asynchronously. The default uncaptured error handler in wgpu **panics**.

Three layers of defense prevent GPU errors from crashing the app:

1. **Error scopes** in `make_render_pipeline()` - wraps shader/pipeline creation with `push_error_scope(Validation)` / `pop_error_scope()`. Catches driver-level compilation failures (e.g. NVIDIA NVVM) and turns them into `Result::Err`.

2. **Custom uncaptured error handler** - set in `WgpuContext::new()` via `device.on_uncaptured_error()`. Logs errors via `tracing::error!` instead of panicking. Safety net for any wgpu errors not wrapped in explicit error scopes.

3. **Device lost callback + auto-recovery** - set via `device.set_device_lost_callback()`. Flips a shared `AtomicBool` on `WgpuContext`. On the next `update()`, `Runtime::recover_from_device_loss()` recreates the device+queue from the existing adapter (adapter and surface survive device loss), clears all GPU state, and resets to an empty graph. The user just needs to re-select their shader to resume.

The error handler setup is extracted into `setup_device_error_handlers()` and `device_descriptor()` helpers (shared by `WgpuContext::new()` and `recreate_device()`).

See `27-Wgpu Error Handling.md` for the full design rationale.

### Switcher Node (Subgraph Execution)

`RtnSwitcher` is a RuntimeNode that holds multiple sub-`RuntimeGraph`s (one per subgraph/scene). Each frame it reads an Int variable from the Blackboard to select the active subgraph, then runs a mini `execute_graph` loop for that subgraph only. On scene change, `on_before_frame()` resets Time and FrameIndex variables in the newly-active subgraph (controlled by a `reset_time_on_scene_change` Bool variable). See `67-Time and FrameIndex Variable Types.md`.

Subgraphs share the parent's `WgpuContext`, `TexturePool`, `ImageLibrary`, `MipmapGenerator`, and command encoder via `ExecutionContext`. Each subgraph has its own `node_caches` and `ResourceStore` to avoid NodeIndex/ResourceId collisions between independent petgraphs.

The `RuntimeGraphDesc` now includes an `output_node_id: Option<RuntimeNodeId>` field, so each subgraph knows its own output node. `RtnSwitcherDesc` contains a `Vec<RuntimeGraphDesc>` (the subgraphs) and a `VariableId` pointing to the scene selection variable.

**Preloading:** `RuntimeNode` has a `preload()` method (default no-op) called on all nodes at graph creation time. `RtnLoadImage` uses it to eagerly load images and cache them in the node; `RtnSwitcher` delegates to all subgraphs (not just the active one). This ensures instant scene switching - images are loaded once and kept alive by the node's cached reference. See `62-Lock Contention and Image Preloading.md`.

See `56-Switcher Node.md` for design decisions.

### Command Encoder Batching

Consecutive GPU nodes share a single `wgpu::CommandEncoder`. The encoder is only flushed (submitted to the GPU queue) when:
- A CPU node has a direct dependency on a GPU node's output (needs the GPU work to be complete)
- The end of the frame is reached

This minimizes GPU queue submissions while correctly handling CPU->GPU->CPU->GPU chains.

### Node Output Caching

Nodes only re-execute when their inputs change. Each node implements `version()` returning a `NodeVersion`:

```rust
enum NodeVersion {
    NeverChanges,       // e.g. transparent pixel - execute once, cache forever
    DependsOn(u64),     // hash of all input versions - skip if hash matches cached
    AlwaysChanges,      // e.g. random values, webcam - always re-execute
}
```

Each node is responsible for hashing ALL its inputs in `version()`, including dependency output versions, variable hashes, and render_size. The `VersionContext` provides helpers: `node_version(id)`, `variable_hash(id)`, `internal_variable_hash(var)`.

Cache invalidation uses hashing instead of version counters - `VariableData::hash_data()` hashes the data bytes directly. No version field on Variable, no `bump_version()` on Blackboard. See `55-Variable System Refactor.md`.

See `5-Node Output Caching.md` for the full design rationale.

### ExecutionContext and VersionContext

Two context structs are passed to nodes:

- **`ExecutionContext`** - passed to `execute()`. Contains everything needed to produce output: wgpu, `&dyn VariableStore` (the Blackboard), node_caches, encoder, texture_pool, image_library, resource_store, mipmap_generator.
- **`VersionContext`** - passed to `version()`. A read-only subset: `&dyn VariableStore`, node_caches, render_size, image_library, resource_store. No wgpu, encoder, or texture_pool.

Both contexts take `&dyn VariableStore` (not `&Blackboard`) so the Runtime is agnostic of the concrete variable storage. `VersionContext` provides `variable_hash(id)` alongside `node_version()` and `resource_version()`.

The `encoder` field on `ExecutionContext` is `&mut Option<...>` so that GPU nodes can access the shared encoder while the Runtime controls its creation and flushing. Bind group creation reads from the other fields, while the render pass borrows the encoder - keeping them separate avoids borrow conflicts.

### TexturePool

GPU textures are expensive to allocate. Instead of creating new textures every frame, nodes acquire them from a `TexturePool` that reuses textures across frames.

The pool uses **Arc reference counting** for automatic lifecycle management:
- Each texture is stored as a `PooledTexture` (newtype around `Arc<wgpu::Texture>`)
- `Arc::strong_count() == 1` -> only the pool holds a reference -> available for reuse
- `Arc::strong_count() > 1` -> someone else holds a reference -> not available
- No explicit release or reclaim needed - dropping references auto-frees them
- Each texture gets a wgpu label `PooledTexture {index}` for GPU debugger identification

```rust
// Acquiring a texture from the pool
let texture = ctx.texture_pool.acquire(&ctx.wgpu.device, &TextureSpec {
    size: ctx.render_size,
    format: wgpu::TextureFormat::Rgba8Unorm,
    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    mip_level_count: max_mip_levels(ctx.render_size),
});
```

`TextureSpec` includes a `mip_level_count` field. The helper `max_mip_levels(size)` computes `floor(log2(max(w, h))) + 1`. Pool matching considers mip level count alongside size, format, and usage.

**Mipmap contract:** Any texture with `mip_level_count > 1` must have mipmaps generated after every write. This currently happens in 2 places: `RtnRenderPass::render()` and `convert_cpu_image_to_gpu()`.

The `PooledTexture` implements `Deref<Target = wgpu::Texture>`, so all `wgpu::Texture` methods work transparently.

### MipmapGenerator

`MipmapGenerator` (in `runtime/src/gpu/mipmap_generator.rs`) generates mipmaps by progressively downsampling each mip level using bilinear filtering. It reuses the same `blit.wgsl` shader as `TextureBlitter`.

Internally it maintains a `HashMap<TextureFormat, MipmapPipeline>`, lazily creating a render pipeline per texture format on first use. Lives on `Runtime` and is passed through `ExecutionContext`. The `generate_mipmaps()` convenience method on `ExecutionContext` handles the split borrow between `encoder` and `mipmap_generator`.

See `24-Mipmap Generation and LOD Bias.md` for the full design rationale.

### TextureBlitter

`TextureBlitter` (in `runtime/src/gpu/texture_blitter/`) copies one texture to another via a fullscreen triangle render pass. Used for final presentation (blit to surface), image resizing, and GPU texture download. The default sampler filter is `Linear` (mag, min, and mipmap). Use `TextureBlitterBuilder::sample_type()` to override.

The `blit()` method takes a `src_is_srgb` parameter to handle color space mismatches at the surface. When the source contains sRGB data and the destination format is sRGB (hardware applies linear->sRGB encoding), the blitter uses an alternate fragment entry point (`fs_main_srgb_to_linear`) that converts sRGB->linear first, so the hardware encoding cancels out. This second pipeline is only created when the destination format is sRGB. Surface format is chosen by `prefer_non_srgb_surface_format()` to avoid the conversion when possible.

See `61-Surface Color Space Handling.md` for the design rationale.

### RuntimeData and ImageData

`RuntimeData` is an enum of possible node output types:
- `Image(ImageData)` - a texture (CPU and/or GPU representation)
- `UniformBuffer(UniformBufferData)` - a GPU uniform buffer (produced by `RtnUniformBuffer`)
- `Buffer(Vec<f32>)` - single-channel float buffer, used as intermediate data inside `PerChannel`
- `MultiChannelBuffer(MultiChannelBufferData)` - multi-channel float buffer with lazy GPU conversion as `R32Float` (produced by audio nodes)
- `FloatNumber(f32)` - a single scalar value (e.g. RMS volume). `PerChannel` converts these to single-element channels in the output `MultiChannelBuffer`. See `63-Volume Node and FloatNumber.md`

`ImageData` holds an optional CPU image, a `ColorSpace` (Srgb or LinearRgb), and a shared GPU cache. The `cpu` field is private - all access goes through the public API. The GPU cache (`Arc<Mutex<Vec<PooledTexture>>>`) stores converted textures per format. Since it's behind an `Arc<Mutex>`, clones of the same `ImageData` share the cache: converting to GPU in one clone makes the result available to all others (interior mutability pattern).

Constructors: `from_cpu(image, color_space, ownership)` and `from_gpu(texture, color_space, ownership)`. Two GPU conversion methods:
- `as_gpu_texture()` - format-agnostic, returns any cached texture or converts from CPU using the color space's default format (Srgb -> `Rgba8UnormSrgb`, LinearRgb -> `Rgba8Unorm`)
- `as_gpu_texture_with_format(format)` - returns a texture in the exact requested format, converting from CPU if needed

Both return `Result<PooledTexture>` (no panics). File-loaded images use `ColorSpace::Srgb` (image files store sRGB bytes). Render pass outputs currently use `ColorSpace::LinearRgb`, though ISF shaders actually output sRGB - this will be corrected when per-node color space tracking is added (see `61-Surface Color Space Handling.md`).

`DataOwnership` (`WontChange` / `MightChange`) signals downstream consumers (e.g. future Feedback nodes) whether the data can be safely held across frames or must be copied.

`ref_count()` returns the number of `ImageData` clones sharing the same data, used by `ImageLibrary` for eviction (if only the library holds a reference, the image can be evicted). It counts via the `gpu_cache` Arc since it's always present and all Arcs clone together.

See `2-TexturePool.md` and `23-ImageData and 3-ImageLibrary.md` for the full design rationale.

### ImageLibrary

`ImageLibrary` provides centralized, deduplicated image loading and flat-color texture creation. It lives in `Runtime` and is passed to nodes via `ExecutionContext`, following the same pattern as `TexturePool`.

- `get_from_file(path)` returns a cached `ImageData` or loads from disk on first access. Paths are canonicalized to deduplicate different relative paths to the same file. Since `ImageData` clones share the GPU cache via Arc, two nodes loading the same image share GPU textures automatically.
- `get_flat_color(r, g, b, a)` returns a cached 1x1 flat-color `ImageData`, keyed by RGBA bit patterns (floats can't implement `Hash` in Rust, so `to_bits()` is used). Used as placeholder for not-yet-written transient buffers and first-frame ping-pong reads. The library holding a persistent reference keeps the pool `ref_count >= 2`, preventing the pool from reclaiming these textures.
- `maybe_cleanup()` is called every frame but only runs eviction every 1s. Both file entries and flat colors unused for 10s with `ref_count() == 1` are evicted.
- A `version` field on each file entry is reserved for future hot-reload support.

See `3-ImageLibrary.md` for the full design rationale.

### Audio Capture and ISF Audio Inputs

ISF `audio` and `audioFFT` input types pass live audio data to shaders as 2D textures (width=samples, height=channels). The implementation has several components:

- **`AudioCapture`** (`runtime/src/audio_capture.rs`) - captures audio from a system input device using `cpal`. Runs on a separate high-priority thread via cpal's callback model. Stores samples in a ring buffer that grows on demand while preserving existing data. Handles device disconnection via cpal's error callback and attempts to reconnect to the same device. Public API uses `Duration` for buffer sizing; sample rate details are internal.

- **`MultiChannelBufferData`** (`runtime/src/multi_channel_buffer_data.rs`) - CPU-side multi-channel float buffer with lazy GPU texture conversion. Uploads raw f32 values as `R32Float` - no ISF-specific transforms. ISF centering and RGBA replication are handled by audio-specific shader sampling functions generated by the compiler.

- **RuntimeNodes:**
  - `RtnAudioInput` - reads from `AudioCapture` for a given `input_duration`, downsamples (by averaging) to `output_sample_count`, outputs `MultiChannelBufferData`
  - `RtnFFT` - operates on single-channel `Buffer`, applies Hann window + real FFT (via `realfft`), max-downsamples to `output_sample_count`, outputs `Buffer`
  - `RtnVolume` - computes RMS volume of a single-channel `Buffer`, outputs `FloatNumber`. See `63-Volume Node and FloatNumber.md`
  - `RtnPerChannel` - decorator that applies an inner single-channel node (like FFT or Volume) to each channel of a `MultiChannelBuffer`. Accepts both `Buffer` and `FloatNumber` from inner nodes. See `59-PerChannel Decorator Node.md`

The compiler wires audio inputs as follows:
- `audio` with `MAX=1`: `AudioInput -> PerChannel(Volume) -> texture` (raw sampling, no centering)
- `audio` with `MAX>1`: `AudioInput -> texture` (waveform sampling, centered around 0.5)
- `audioFFT`: `AudioInput -> PerChannel(FFT) -> texture` (raw sampling, no centering)

`AudioCapture` is lazily activated when `set_runtime_graph()` detects `AudioInput` nodes (recursive search through subgraphs). Dropped when the graph doesn't need audio. The user's device preference is stored by the editor UI, not the Runtime.

The `ExecutionContext` and `SharedContext` carry an `Option<&AudioCapture>` field so audio nodes can access the capture data.

See `58-ISF Audio.md` and `59-PerChannel Decorator Node.md` for design rationale.

### MIDI Controller Support

MIDI input allows users to map physical controllers (knobs, faders, buttons, pads) to Blackboard variables. Unlike audio (which flows through the render graph), MIDI is a control surface that writes directly to variables.

**Architecture:**

`MidiManager` is independent of `Runtime` -- it has its own `Arc<Mutex>` static (`MIDI_MANAGER`) in the editor to avoid lock contention with the render thread. Types are defined in the `runtime` crate, instantiated by the editor.

- **`MidiManager`** (`runtime/src/midi.rs`) -- manages MIDI connections and mappings. Opens all available input ports automatically using `midir`. Callbacks parse raw bytes via `wmidi` into `MidiEvent`s pushed to a thread-safe queue. Holds a `HashMap<MidiEventId, MidiAction>` mapping table. Port refresh (close all + reopen all) is internally throttled to once per second.

- **`MidiEvent`** -- carries `device_name` (sanitized `port_name()`), `channel`, and `MidiEventKind`. All values normalized to 0.0..1.0 (CC, Pitch Bend, velocity).

- **`MidiEventId`** -- identity of an event excluding the value. HashMap key for mapping lookup. One variant per message type with `device_name + channel + type-specific id`.

- **`MidiAction`** -- `SetValue { variable_id, value: VariableData }` or `MapContinuous { variable_id }`. MapContinuous interpolates into the variable's min..max using metadata. Supports all variable types including Enum (maps knob position to enum index) and Event (triggers on any MIDI input).

- **Learn mode** -- toggle button in MIDI settings panel. While active: green outline = mapped, dashed = mappable, gold = current target, blue fade = just triggered. Click an item to target it, next MIDI event creates the mapping. Mode stays active for quick multi-mapping. Action type auto-detected from MIDI message.

- **Polling** -- `use_future` loop at 5ms in the editor's `App` component. All three locks (MIDI, LEARN, BLACKBOARD) acquired with `try_lock()` together to avoid blocking the async runtime. Flow: refresh ports if changed -> drain events -> process learn -> apply mappings to Blackboard. See `62-Lock Contention and Image Preloading.md`.

**Key files:**
- `runtime/src/midi.rs` -- `MidiManager`, `MidiEvent`, `MidiEventId`, `MidiAction`, event parsing and application
- `editor/src/midi_mappings.rs` -- `LearnTarget`, `MidiLearnState`, learn completion logic
- `editor/src/midi_settings.rs` -- Dioxus UI: port count, learn toggle, mapping list

**Statics:** `MIDI_MANAGER: OnceLock<Arc<Mutex<MidiManager>>>` and `MIDI_LEARN: OnceLock<Arc<Mutex<MidiLearnState>>>` in the editor, alongside `RUNTIME` and `BLACKBOARD`.

See `60-MIDI Controller.md` for design rationale.

### RtnUniformBuffer

`RtnUniformBuffer` is a RuntimeNode that owns a persistent GPU uniform buffer. Instead of recreating the buffer every frame, it:

- Allocates the GPU buffer once (on first `execute`)
- Tracks per-uniform version snapshots to detect which uniforms changed
- Does partial updates via `queue.write_buffer()` - only the changed bytes are written
- Returns a `RuntimeData::UniformBuffer` containing a clone of the `wgpu::Buffer` handle (cheap, ref-counted)

The compiler creates this node and passes its `RuntimeNodeId` to the shader's `BindGroupDesc::UniformBuffer { node_id }`. The shader node then looks up the buffer from the uniform buffer node's output when creating bind groups.

See `6-Uniform Buffer as RuntimeNode.md` for the full design rationale.

### RtnResize

`RtnResize` is a RuntimeNode that resizes its input image to the global render size. The compiler injects it automatically after the output pass when that pass has a custom render size (e.g. ISF `WIDTH`/`HEIGHT` expressions). This guarantees the graph always outputs an image at the requested render size.

It is a CPU-kind node that delegates to `ImageData::resized()`, which picks the optimal path (GPU resize if data is on GPU, CPU resize if only CPU data). The descriptor stores placement (`ResizePlacementDesc`) and filter (`ResizeFilterDesc`) for future user configurability; the compiler currently defaults to `Fit + Linear`.

See `34-Resize Node in RuntimeGraph.md` for the full design rationale.

### Resource System

Resources are persistent cross-frame data owned by the Runtime, referenced by nodes via `ResourceId`. Unlike node outputs (which are cached versions of computed data), resources persist across frames by design and have their own version tracking.

**Descriptor side** (`runtime_desc`): `ResourceId` (UUID-based, like `RuntimeNodeId`), `ResourceDesc` enum (currently `PingPongTexture` variant), and `PingPongTextureDesc` (stores the texture format). `RuntimeGraphDesc` has a `resources` field alongside `nodes`.

**Runtime side**: `ResourceStore` holds `HashMap<ResourceId, Resource>`. Lives on `Runtime` as a sibling field of `graph` and `node_caches` (not inside RuntimeGraph, to avoid borrow conflicts). Created from descriptors in `set_runtime_graph()`. All methods return `Result` (no panics on missing resources).

### PingPongTexture

A pair of GPU textures that alternate read/write roles across frames. Used by persistent ISF buffers (Game of Life, motion blur, persistent buffers).

- **Lazy allocation**: Textures are `Option<PooledTexture>`, allocated from `TexturePool` on first use
- **Resize detection**: Tracks `current_size` and reallocates when render_size changes (state is lost on resize)
- **Version tracking**: `version: u64` bumped on each swap, queried by downstream nodes' `version()` to detect changes

Key methods: `read_texture()` returns the current read side (last frame's output). `acquire_for_write_and_swap_textures()` returns the write side, then swaps the read/write indices and bumps the version.

**Critical ordering rule**: Bind groups must be created BEFORE `acquire_for_write_and_swap_textures()`, because PingPongRead needs the pre-swap state. `RtnRenderPass::render()` enforces this: (1) create bind groups, (2) acquire write target, (3) render pass.

### RtnRenderPass - Output Target and Format

`RtnRenderPass` (in `runtime/src/gpu/rtn_render_pass.rs`, formerly `RtnFullscreenShader`) has two additional fields beyond the pipeline and bind groups:

- **`output_target: OutputTargetDesc`** - where to render. `TransientTexture` acquires from the pool (default behavior). `PingPongWrite { resource_id }` renders to the write side of a PingPongTexture resource.
- **`output_format: wgpu::TextureFormat`** - used for both pipeline creation and texture creation. Defaults to `Rgba8Unorm`, but ISF passes with `FLOAT: true` use `Rgba32Float`.

The `version()` method hashes all bind group inputs, including resource versions for `PingPongRead` sources. The `execute()` method sets `DataOwnership::MightChange` for PingPongWrite outputs (since the texture will be overwritten next frame).

### RenderPipelineDesc and make_render_pipeline

`RenderPipelineDesc` (in `runtime_desc/src/gpu_desc/render_pipeline_desc.rs`, formerly `FullscreenPipelineDesc`) describes a complete render pipeline with both vertex and fragment shaders. The compiler always provides both shader sources; the runtime never generates its own shaders.

`make_render_pipeline()` (in `runtime/src/gpu/render_pipeline.rs`) creates the wgpu pipeline from the descriptor. It returns `Result<(wgpu::RenderPipeline, Vec<wgpu::BindGroupLayout>)>` - the layouts are returned so `RtnRenderPass` can reuse them when creating bind groups each frame. It validates the bind group count against the device limit before creating the pipeline, preventing wgpu validation panics.

## ISF Compilation

The compiler (`compile_isf.rs`) generates one `RtnRenderPass` per ISF pass, all sharing a single `RtnUniformBuffer` node. ISF files use the `.fs` extension (matching ISF ecosystem convention), with optional `.vs` vertex shaders alongside.

`compile_isf` accepts `Option<&Path>` for the node folder (allows remote shaders without a disk path), `Option<&str>` for explicit vertex shader code (avoids disk lookup for online shaders), and a `&Path` fallback image (test pattern for when the node folder is unavailable). Image inputs fall back to the test pattern; IMPORTED images also fall back gracefully.

### ISF Version Support

Both ISF v1 and v2 are supported. `IsfVersion` enum (V1/V2) is determined from the `ISFVSN` metadata field at parse time (in `isf.rs`). Missing ISFVSN means v1. Future versions (>2) are treated as v2 with a warning.

For v1 shaders, the compiler applies automatic conversion before any other processing:
- `vv_FragNormCoord` -> `isf_FragNormCoord` and `vv_vertShaderInit` -> `isf_vertShaderInit` via `replace_keyword()`
- v2-only builtins (`TIMEDELTA`, `DATE`, `FRAMEINDEX`) and the `IMG_SIZE` function are not generated, to prevent name conflicts with user-defined variables/functions
- The v1 `PERSISTENT_BUFFERS` JSON field (array or dict syntax) is resolved into per-pass `PERSISTENT`/`FLOAT`/`WIDTH`/`HEIGHT` fields at parse time, so the compiler always sees v2-style passes

See `20-ISF Versions.md` for the full design rationale.

### Vertex Shader Support

The compiler always generates both vertex and fragment shaders:

- **Without a `.vs` file**: A minimal default vertex shader is generated (fullscreen triangle, 3 vertices). It only outputs `isf_FragNormCoord` as a varying.
- **With a `.vs` file**: The custom vertex shader code is loaded, and a header is injected providing `isf_vertShaderInit()` (fullscreen quad, 6 vertices) plus the shared preamble (UBO declarations, texture bindings, ISF helpers). Custom vertex shaders are compiled per-pass (they may use `PASSINDEX`).

Several GLSL compatibility transformations are applied:
- `varying` -> `in`/`out` via word-boundary-aware text replacement
- `texture2D`/`texture2DRect` -> `texture`, `gl_VertexID` -> `gl_VertexIndex`, `gl_InstanceID` -> `gl_InstanceIndex`
- `__VERSION__` = 450 via naga defines (so `#if __VERSION__ <= 120` guards take the modern branch)
- All varyings get explicit `layout(location = N)` assignments (naga auto-assigns location 0 to everything otherwise). Array varyings are flattened into individual variables.
- Fragment shaders that declare varyings without a corresponding `.vs` file get a clear error message.
- `gl_Position` is write-only in Vulkan/WGSL, but ISF vertex shaders read it back after `isf_vertShaderInit()`. The compiler works around this by replacing `gl_Position` with a readable `_isf_gl_Position` intermediary in user code, renaming user's `main` to `_isf_user_main`, and appending a wrapper `main()` that copies to `gl_Position`.

See `11-ISF Vertex Shader.md` for the full design rationale.

### Built-in Uniform Dependency Analysis

The compiler only adds built-in uniforms that the shader actually uses. Since GLSL comments are already stripped at the start of the pipeline (see Compilation Flow step 2), it uses word-boundary-aware keyword search (`contains_keyword()`) to detect usage without false positives from commented-out code. This avoids unnecessary cache invalidation -- e.g. a shader that doesn't use TIME won't re-render every frame. Additionally, v2-only builtins (TIMEDELTA, FRAMEINDEX, DATE) are skipped entirely for v1 shaders, to prevent name conflicts with user-defined variables. Similarly, `IMG_SIZE` expansion is only performed for v2+ shaders.

TIME and TIMEDELTA create a per-ISF `Variable::Time` and use `VariableField::Time(TimeField::Time | TimeField::DeltaTime)` to extract the appropriate field. FRAMEINDEX creates a per-ISF `Variable::FrameIndex`. `UniformSourceDesc::BlackboardVariable` has an optional `VariableField` for this purpose. See `67-Time and FrameIndex Variable Types.md`.

See `15-Built-in Uniform Dependency Analysis.md` for the full design rationale.

### ISF Inputs as Unnamed UBO Members

ISF input variables (floats, ints, colors, bools, etc.) and built-in uniforms (TIME, RENDERSIZE, etc.) are declared in unnamed uniform blocks. This means UBO members are directly accessible as global-scope names in GLSL, without needing an instance name prefix or `#define` macros:

```glsl
layout (set = 0, binding = 0) uniform _coollab_UniformBufferObject {
    float CELLSIZE;
};
// CELLSIZE is now a global name, usable even in global initializers
```

Both the main UBO (set 0) and the per-pass RENDERSIZE UBO (set 1) are unnamed. Built-in uniforms use their ISF names directly as UBO member names (e.g. `TIME`, `RENDERSIZE`).

**Bool handling**: GLSL UBOs can't reliably store `bool`, so bool ISF inputs are stored as `uint` in the UBO with a `_coollab_bool_` prefix (to avoid collision with user code). A global `bool {name} = (_coollab_bool_{name} != 0u);` is declared in the shared preamble, using a non-const global initializer (which naga handles correctly thanks to our fix - see `45-Non-const Global Initializers in naga.md`). The `is_bool()` trait method on `VariableContent` identifies which inputs need this treatment. See `41-Bool Input Global Variable.md`.

See `22-Unnamed UBO for ISF Inputs.md` for the full design rationale.

### ISF Image Sampling

ISF image sampling is handled by `expand_isf_image_calls()` in Rust before naga compilation, matching the official ISF implementation (VVISFKit's `ISFDoc.cpp`). There are two mechanisms:

**ISF-specific functions** (`IMG_NORM_PIXEL`, `IMG_PIXEL`, `IMG_THIS_PIXEL`, `IMG_SIZE`, `texture2DRect`): expanded to per-image GLSL helper functions. The compiler generates these helpers with overloads for optional LOD bias:
- `_coollab_img_norm_pixel_{name}(vec2 coord)` and `(vec2 coord, float bias)` -- samples with normalized coords + Y-flip
- `_coollab_img_pixel_{name}(vec2 coord)` and `(vec2 coord, float bias)` -- samples with pixel coords + Y-flip + size division

E.g. `IMG_NORM_PIXEL(img, uv)` -> `_coollab_img_norm_pixel_img(uv)`, `IMG_SIZE(img)` -> `imgCoollabSize`.

**Direct texture calls** (`texture2D`, `texture`): handled by sampler aliases + inline Y-flip. After ISF function expansion, standalone image name references are replaced with combined sampler constructors (`iChannel0` -> `sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler)`). Then all `texture2D`/`texture` calls get their coordinate argument wrapped in `_coollab_flip_y(coord)` (a helper in the preamble that does `vec2(coord.x, 1.0 - coord.y)`). This approach supports both direct calls (`texture2D(iChannel0, uv)`) and indirect usage through function parameters (`texture2D(tex, uv)` where `tex` is a `sampler2D` parameter). See `42-Sampler Alias and Inline Y-Flip.md`.

The expansion runs before `opengl_to_vulkan_compat()` and before `main` -> `_isf_user_main` renaming. It is applied to both fragment and vertex user code.

After expansion, `check_unexpanded_image_calls()` flags any remaining ISF image function calls or `texture2DRect()` calls as errors (unknown image references). Direct `texture`/`texture2D` calls are not checked since the sampler alias + Y-flip handles them generically.

See `21-ISF Image Sampling Macro Expansion.md` and `42-Sampler Alias and Inline Y-Flip.md` for the full design rationale.

### Y-Coordinate Convention

ISF shaders expect OpenGL conventions (Y=0 at bottom), but wgpu textures have Y=0 at top. The coordinate handling works as follows:

- **`isf_FragNormCoord`**: Already in OpenGL convention because wgpu clip space is Y-up (like OpenGL). No flip needed in the vertex shader.
- **`gl_FragCoord`**: A `#define` hack flips Y so it matches OpenGL convention (`RENDERSIZE.y - gl_FragCoord.y`).
- **Sampling functions** (`_coollab_img_norm_pixel_{name}`, `_coollab_img_pixel_{name}`): Convert from OpenGL coords to wgpu texture UV by flipping Y at the sampling boundary. This is where the convention mismatch is resolved.
- **Imported images**: Loaded without `.flipv()` since image files and wgpu textures share the same convention (Y=0 at top).
- **Output blit** (`blit.wgsl`): Flips Y for final screen display.

This design ensures ping-pong texture feedback reads sample correctly: the shader computes in OpenGL coords, sampling flips to wgpu UV, and the rendered texture has wgpu convention. Next frame's read applies the same flip, preventing accumulating Y-flip artifacts.

See `18-ISF Y-Flip Fix for Ping-Pong Textures.md` for the full analysis.

### Compilation Flow

1. **Parse ISF metadata**: Extract `PASSES`, `INPUTS`, `IMPORTED`. Determine ISF version from `ISFVSN`. Resolve v1 `PERSISTENT_BUFFERS` into per-pass fields
2. **Strip comments**: Remove all GLSL comments (`//` and `/* */`) from fragment and vertex code immediately after parsing, before any other text processing. This is critical because byte-level text functions (`replace_keyword`, `expand_single_pattern`) corrupt non-ASCII UTF-8 bytes in comments, causing exponential string growth. See `26-Early Comment Stripping.md`
3. **v1 compatibility**: For v1 shaders, apply `vv_` -> `isf_` prefix replacements on fragment and vertex code
3. **Check for custom vertex shader**: Look for a `.vs` file with the same base name
3. **Collect named buffers**: For each pass with a `TARGET`, record the buffer name. For persistent buffers (`PERSISTENT: true`), create a `ResourceDesc::PingPongTexture` with the appropriate format
4. **Build shared shader code**: All passes share the same GLSL source. Built-in uniforms are conditionally added based on actual usage (see Built-in Uniform Dependency Analysis above). UBO fields, per-image helper functions, and named buffer texture declarations are identical across passes. A separate unnamed `RenderSizeUBO` block is generated for per-pass render sizes. ISF image calls in user code are expanded to per-image function calls (see ISF Image Sampling above). Bool inputs are declared as global `bool` variables and initialized in the wrapper `main()` (see `41-Bool Input Global Variable.md`). Function definitions are topologically reordered so callees appear before callers, and forward declarations are removed (naga doesn't support them). Overloaded functions (same name, different signatures) are grouped as a single node in the dependency graph - original order preserved within each group. See `36-Function Reordering for Forward Declarations.md`. Dead code after `return`/`discard`, missing returns in non-void functions, `sampler2D` as function parameters, and non-const global initializers referencing uniforms are all handled directly by our naga fork (see `43-Naga GLSL Fixes Upstreamed.md` and `45-Non-const Global Initializers in naga.md`). Both vertex and fragment shader code are produced. The INPUTS loop is split: variable inputs are processed first (to determine if a UBO is needed), then image inputs (which need to know the starting binding index).
5. **Compile per-pass naga modules**: Each pass gets `#define PASSINDEX <i>` and `#define __VERSION__ 450` via naga's defines parameter. Fragment modules are always per-pass. Vertex modules are per-pass for custom vertex shaders, or a single shared module cloned for all passes for the default vertex shader.
6. **Create shared UBO node** (conditional): One `RtnUniformBuffer` for all passes (same layout, same variables). Skipped entirely if no uniforms exist (no built-in uniforms used + no variable inputs).
7. **Create RENDERSIZE UBO nodes**: One per distinct `(WIDTH, HEIGHT)` expression pair. Passes sharing the same expressions reuse the same UBO node
8. **Per-pass loop**: For each pass, build bind groups with the current named buffer sources, create the `RtnRenderPass` node, then update transient buffer sources for subsequent passes
9. **Resize node injection** (conditional): If the output pass has a custom size (`WIDTH` or `HEIGHT` set), append a `RtnResize` node that depends on the output pass. This becomes the new output node, guaranteeing the graph outputs at the requested render size. See `34-Resize Node in RuntimeGraph.md`

### Named Buffer Source Evolution

Named buffer texture sources evolve during the per-pass compilation loop:
- **Persistent buffers** -> `PingPongRead { resource_id }` from the start, never changes
- **Transient buffers** -> start as a `FlatColor { r: 1, g: 0, b: 1, a: 1 }` placeholder (magenta, to make uninitialized reads obvious), updated to `RuntimeNode { id }` after the pass that writes them

This ensures each pass reads the correct data: transient buffers from earlier passes, persistent buffers from the resource's read side.

### Bind Group Packing

Resources are packed into 2 bind groups organized by update frequency, to stay within wgpu's 8-group limit:

- **Group 0 (shared across all passes):** Main UBO at binding 0 (if the shader has any uniforms), then imported images and input images. Identical for every pass. When an ISF has no inputs and no used built-in uniforms, the UBO is skipped entirely and images start at binding 0. The group can be completely empty (wgpu accepts this).
- **Group 1 (per-pass):** RENDERSIZE UBO at binding 0, then named buffer textures. Varies per pass because each pass reads different named buffers.

Each texture occupies 3 consecutive bindings (texture view, sampler, size uniform). `BindGroupDesc` is a struct with `entries: Vec<BindGroupEntryDesc>`, and `BindGroupLayoutDesc` wraps `Vec<BindGroupLayoutEntryDesc>`. The compiler builds 2 `BindGroupLayoutDesc` and 2 `BindGroupDesc` per pass.

At runtime, `make_bind_group` uses a two-phase approach: first resolve all texture sources to `PooledTexture` (needs mutable access for lazy CPU->GPU upload), then build the `wgpu::BindGroupEntry` array (immutable access).

See `8-Multipass ISF and Resource System.md` and `12-Bind Group Packing.md` for the full design rationale.

### Per-Pass Render Size

ISF passes can specify `WIDTH` and/or `HEIGHT` as math expressions (e.g. `"$WIDTH/2.0"`, `"floor($WIDTH*0.02)"`, `"max(floor($WIDTH*0.02),1.0)"`). Expressions can reference `$WIDTH`, `$HEIGHT` (the global render size), and `$inputVarName` (ISF input variables).

**Descriptor side** (`runtime_desc`): `RenderSizeDesc` stores the raw expressions plus metadata extracted by the compiler: which variables are referenced (`VariablesToInject` with both expression name and blackboard ID), and whether the expression depends on the global render size.

**Runtime side**: `RenderSizeEvaluator` (in `evaluate_size_expression.rs`) preprocesses `$` -> `_v_` prefix, validates expressions at construction time, and evaluates them each frame using `meval::eval_str_with_context` with a `meval::Context` that provides math functions (`floor`, `ceil`, `round`) and variable values. Two places use it: `RtnRenderPass` (to determine the output texture size) and `RtnUniformBuffer` (to write the RENDERSIZE uniform value).

**Version tracking**: Smart dependency tracking avoids unnecessary re-renders. If no `$WIDTH`/`$HEIGHT` appear and no variables are referenced (fixed size like `500`), the render size never triggers cache invalidation.

See `9-ISF Render Size Expressions.md` for the full design rationale.

### Debug Print

`print_runtime_graph_desc()` (in `runtime_desc/src/print_runtime_graph_desc.rs`) dumps a human-readable text representation of the entire `RuntimeGraphDesc`. It assigns short IDs (`N0`, `N1`, `R0`) for readability and shows node/resource labels, bind group contents (with referenced node labels), shader WGSL source, uniform sources, and output targets. Used during compilation to inspect the generated graph.

### RtnUniformBuffer Internals

`RtnUniformBuffer` stores `Vec<Uniform>` where `Uniform` is a runtime pendant of `UniformDesc`. The `UniformSource` enum mirrors `UniformSourceDesc` but the `RenderSize` variant holds the `RenderSizeEvaluator` directly, avoiding a parallel vec. Each `Uniform` is self-contained with `version()` and `write_bytes()` methods. The `BlackboardVariable` source carries an optional `VariableField` to extract specific fields from compound types (e.g. `TimeField::DeltaTime` from a Time variable).

## Snapshot Test Infrastructure (`src-apps/tests`)

Automated image comparison tests for ISF shaders. Renders shaders headlessly and compares output against reference PNGs.

See `29-Snapshot Test Infrastructure.md` for design rationale.

### Structure

```
src-apps/tests/
  test-files/isf/      # ISF test files organized by category (basic/, image/, etc.)
  test-files/failing/  # Known-failing tests (skipped by default)
  reference/           # Flat folder of reference PNGs
  tmp/                 # Generated on run: failed test outputs for comparison
```

### How it works

1. Discover `.fs` files in `test-files/`, load optional JSON config per file
2. Compile each ISF file once, then run each test case (different variable overrides, frames, resolutions)
3. Compare rendered output against reference images using per-pixel RGBA comparison with a tolerance threshold
4. Report pass/fail with colored output; optionally print benchmark timings

### Test configuration

Each ISF file can have an accompanying `.json` file (same stem) with an array of test cases. Each test case can override `width`, `height`, `frames`, and `variables`. Default resolution is 128x96, default frame is 0.

### CLI options

- `--folder <PATH>` / `--file <NAME>` - filter which tests to run
- `--update-refs` - overwrite all reference images
- `--create-refs` - generate references only for new tests
- `--benchmark` - measure render time per frame (excludes compilation/setup)
- `--verbose` / `-v` - print each test name as it runs

### Runtime reuse

The wgpu context is created once and reused across all tests via `Runtime::reset()`. In benchmark mode, GPU caches (texture pool, image library) are cleared per test for fairness. In normal mode, caches are kept for speed.

### Stale reference detection

In compare mode, before running tests for an ISF file, the runner checks for reference images that don't match any current test case/frame combination. Stale references cause an error directing the user to `--update-refs`.

### Runtime::reset()

`Runtime::reset(reset_gpu_caches: bool)` clears all state (node caches, time tracking) while preserving the wgpu context. Time and FrameIndex state is per-variable in the Blackboard (not on Runtime), so a fresh Blackboard automatically starts at zero. When `reset_gpu_caches` is true, also clears texture pool, image library, resource store, and mipmap generator.