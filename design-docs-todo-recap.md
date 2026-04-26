# Design-doc TODOs and notes-for-later — recap

Extracted from each design doc. Move these to Obsidian, then delete this file.

The original sections have been removed from the docs. Three sections that *looked* like TODO sections (because they contained "TODO" or "deferred" in the heading) but were actually decision records were restored to their docs and are NOT included here:
- 7-Runtime Caching: "Cross-frame caching beats intra-frame memory optimization" (now Decision 5)
- 24-Mipmap Generation: "Mipmap safety contract: comment instead of typestate"
- 44-Forward Declarations: "Single-pass with deferred function call resolution" (rejected alternative)

---

## From [1-RuntimeGraph Execution.md](Design Docs/1-RuntimeGraph Execution.md)

- **Bind group caching**: Don't recreate bind groups + layouts every frame when inputs haven't changed (`bind_group.rs` TODOs)

### Format Negotiation and Conversions

Big upcoming topic. Core question: who handles format conversions between nodes — the Compiler or the Runtime?

A node might produce data in various formats:
- A shader node naturally outputs a GPU texture, but a downstream CPU node needs a CPU image
- A node outputs in sRGB, but the next node expects LinearRGB
- Some nodes don't care about their input format at all (e.g. swap red and green channels works in any color space)
- A node's output might be consumed by multiple downstream nodes, each needing a different format

**Approach 1 — Compiler-side conversions**: Compiler analyzes the graph, injects explicit conversion nodes. Pros: clean separation, runtime stays simple, conversions visible in graph, can optimize globally. Cons: harder with dynamic graphs (Switcher); compiler might force suboptimal format choices (e.g. a Switcher would always have to output the same format even if scenes naturally produce different ones).

**Approach 2 — Runtime-side conversions**: Nodes check format and convert lazily. Pros: simple, naturally handles dynamic graphs (Switcher), no compiler awareness of formats. Cons: small per-frame check overhead (negligible), runtime is slightly more complex.

**Producer-side format selection**: Some nodes can produce or consume several formats natively. Negotiate optimal format: query producer for what it can output, query consumer for what it can accept, pick the best common format (or insert cheapest conversion). Especially relevant for color spaces.

Current thinking: runtime-side wins because of the Switcher problem. Compiler-side could be reconsidered if a clean way is found without performance hit.

### Other
- **CPU parallelism**: Topo-sorted loop can spawn tasks for independent CPU nodes (same DAG level).

---

## From [2-TexturePool.md](Design Docs/2-TexturePool.md)

- **Feedback node**: Hold `PooledTexture` across frames. Check `DataOwnership` to decide blit vs claim. Need to solve `RuntimeNode::execute(&self)` mutability (currently immutable).
- **Pre-allocation**: `pool.preallocate(specs)` called at graph creation. Compiler computes budgets.

---

## From [3-ImageLibrary.md](Design Docs/3-ImageLibrary.md)

- **Hot-reload**: File watching + version bumping deferred. The `version` field and `version()` method are in place. When a file changes, `reload()` would re-load, bump version, and the next frame would pick up the new data.

---

## From [5-Node Output Caching.md](Design Docs/5-Node Output Caching.md)

- **Bind group caching**: Cache GPU bind groups across frames when inputs haven't changed. The uniform buffer is now persistent, but `wgpu::BindGroup` objects are still recreated each frame.
- **Image hot-reload**: `ImageLibrary` already has per-entry `version`. Wire up a file watcher to bump it.

---

## From [6-Uniform Buffer as RuntimeNode.md](Design Docs/6-Uniform Buffer as RuntimeNode.md)

- **Compiler buffer splitting**: Compiler could split uniforms into multiple buffers — shared buffer for frequently-changing data (time, delta_time) used by all shaders, per-shader buffers for variables only that shader uses.
- **Node-managed caching**: With `&mut self`, each node could manage its own output cache. Runtime always calls `execute()` and lets the node decide. Simplifies the runtime loop (no version check phase = fewer borrow conflicts).
- **Bind group caching**: GPU buffer is reused, but the `wgpu::BindGroup` is still recreated each frame. Cache when the buffer handle hasn't changed.

---

## From [8-Multipass ISF and Resource System.md](Design Docs/8-Multipass ISF and Resource System.md)

- **NoCaching optimization**: Transient intermediate pass outputs don't need cross-frame caching since all passes in a chain depend on the same UBO (skip/execute together). Compiler could mark them. Correctness-neutral, memory-only.
- **Content-preserving resize**: When PingPongTextures resize, state is lost. Could optionally upscale/downscale to preserve content.
- **First-frame initialization**: PingPongTexture read side is GPU-uninitialized on first use. ISF shaders typically guard with `if (FRAMEINDEX == 0)`. Could clear to transparent on allocation.

---

## From [11-ISF Vertex Shader.md](Design Docs/11-ISF Vertex Shader.md)

- **Hot-reload for `.vs` files**: Currently only `.fs` files are watched. When a `.vs` changes, the user must touch the `.fs` to trigger recompilation.
- **Vertex shader testing**: `3d_rotate.fs` and `vertex_manipulator.fs` added as test nodes. bloom.vs, edges.vs, sharpen_luminance.vs, soft_blur.vs, multi_pass_gaussian_blur.vs from VDVX repo all compile. `gl_Position` workaround applied but visual testing of position-modifying shaders not yet confirmed.
- **Y-flip consistency**: `isf_FragNormCoord` currently has Vulkan Y convention. `IMG_THIS_PIXEL` uses the varying so the Y-flip hack isn't involved in texture sampling. Remaining `gl_FragCoord` Y-flip hack is only for standalone `gl_FragCoord` references in user code.

---

## From [12-Bind Group Packing.md](Design Docs/12-Bind Group Packing.md)

- **Reuse Group 0 bind group across passes**: Group 0 is identical for all passes of the same ISF — could create once and reuse. Currently recreated per-pass per-frame.
- **Bind group caching across frames**: Both groups could be cached when inputs haven't changed (version tracking already exists).

---

## From [15-Built-in Uniform Dependency Analysis.md](Design Docs/15-Built-in Uniform Dependency Analysis.md)

- Could extend to ISF INPUT variables: if a shader declares an input but never uses it, skip adding it to the UBO. Lower priority — user variables change infrequently. Edge case: an INPUT only used in a WIDTH expression, but then RENDERSIZE likely changes too so we'd re-render anyway.

---

## From [19-Online ISF Shader Browser.md](Design Docs/19-Online ISF Shader Browser.md)

- **Category extraction**: Background-fetch all shader metadata to extract ISF CATEGORIES and group shaders. Low priority since search works.
- **Shader content caching**: Currently re-fetches on each click. Add in-memory cache.
- **ETag / conditional requests**: Use HTTP ETags for the GitHub tree API.
- **Thumbnail generation**: Complex, low priority.
- **ISF editor category filtering**: `?category=NAME` parameter.
- **ISF editor featured/starred sorting**: API supports `?featured=true` and `?sort=stars`.

---

## From [20-ISF Versions.md](Design Docs/20-ISF Versions.md)

- **ISF v3**: A v3 spec is "proposed" (would add 3D geometry support) but doesn't exist yet. Our future-version handling (warn + treat as V2) is ready for it.

---

## From [23-ImageData and ImageLibrary.md](Design Docs/23-ImageData and ImageLibrary.md)

- ColorSpace should eventually be attached to the CPU image data directly (currently on `ImageData`), since we might have several CPU representations in different color spaces.
- GPU->GPU format conversion (via a blit render pass) is not yet implemented — `as_gpu_texture_with_format` has a TODO for this.
- `convert_image_to_format` still uses `panic!` for unsupported formats — acceptable since it's a private function only called with known formats, but could be `Result` for consistency.

---

## From [24-Mipmap Generation and LOD Bias.md](Design Docs/24-Mipmap Generation and LOD Bias.md)

- Typestate pattern for mipmap safety (TODO in `texture_pool.rs`) — could be implemented if we find bugs from forgotten mipmap generation.
- Sampler configuration (address mode, filter mode) is still hardcoded — existing TODO in `bind_group.rs`.

---

## From [27-Wgpu Error Handling.md](Design Docs/27-Wgpu Error Handling.md)

- Investigate specific ISF shaders that trip NVVM (e.g. `SpaceIsThePlace.fs` has a stray `.6;` expression statement that might confuse the NVIDIA compiler).

---

## From [28-Custom SPIR-V Generation.md](Design Docs/28-Custom SPIR-V Generation.md)

Open investigation — NVIDIA rejects naga-generated SPIR-V for shaders with nested loops + GLSL builtin calls. Things to try:

- **Validate SPIR-V with `spirv-val`** — would tell us if it's invalid SPIR-V (naga bug) or valid SPIR-V that NVIDIA rejects (driver bug).
- **Use `shaderc`/glslang instead of naga for GLSL->SPIR-V** — Google's glslang wrapper produces NVIDIA-compatible SPIR-V (same path as the reference ISF implementation). Adds a C++ dependency.
- **File a naga bug** with minimal repro: nested for loop + any built-in function = NVIDIA SPIR-V rejection.
- **Re-test on current wgpu** — we're now on wgpu 29 (was wgpu 27 when this was investigated). Codegen may have changed.

---

## From [29-Snapshot Test Infrastructure.md](Design Docs/29-Snapshot Test Infrastructure.md)

- Tests are ISF-only for now; expand to all compiler/runtime features later.
- Tests currently rely on the runtime using a fixed framerate. When the runtime switches to real-time delta time by default, tests (and video export) will need to explicitly request fixed framerate to stay deterministic.

---

## From [30-ISF VSCode Extension.md](Design Docs/30-ISF VSCode Extension.md)

- **Publish to Marketplace** — move to separate repo, add `LICENSE`, `README`, icon, publisher ID.
- **Formatter conflict** — our `DocumentFormattingEditProvider` for `isf` delegates GLSL formatting to whatever GLSL extension is installed. If no GLSL formatter is installed, only JSON formatting runs.
- **Extension-specific GLSL configuration** — `glsl-extension-config.ts` detects installed GLSL extensions and offers to configure them. Currently unused since shadow files handle preamble injection.

---

## From [34-Resize Node in RuntimeGraph.md](Design Docs/34-Resize Node in RuntimeGraph.md)

- **Encoder sharing**: Rethink the CPU/GPU node distinction so that nodes like Resize can use the shared encoder when doing GPU work, without being classified as either purely CPU or GPU.
- **User-configurable placement**: Each scene / high-level node with a custom render size should have a UI option to choose the resize behavior.

---

## From [39-Default Returns for naga.md](Design Docs/39-Default Returns for naga.md)

- Support user-defined struct return types (would need a way to construct a zero-value, e.g. `TypeName(0)`).
- The same-line `} else if (x) return y;` pattern detection could be more robust for deeply nested cases.

---

## From [42-Sampler Alias and Inline Y-Flip.md](Design Docs/42-Sampler Alias and Inline Y-Flip.md)

- Consider removing the per-image `_coollab_img_norm_pixel_*` helper functions if the sampler alias + Y-flip approach can fully replace them (currently kept for `IMG_NORM_PIXEL` etc. expansions and `texture2DRect` which needs image size).

---

## From [47-UI Framework Evaluation.md](Design Docs/47-UI Framework Evaluation.md)

- Monitor Blitz CSS support matrix at https://blitz.is/status/css.
- When 2D transform hit detection is fixed in Blitz, switch infinite canvas from manual offsets to CSS transform.
- Investigate Blitz's form event completeness before building complex variable editors.
- The full evaluation with tier rankings is saved in the plan file.

---

## From [48-Multi-Window.md](Design Docs/48-Multi-Window.md)

- **Phase 4: Per-monitor frame pacing**: Detect monitor refresh rates; mailbox present mode with per-window timing; fallback to threaded Fifo present for monitors that don't support mailbox.

---

## From [49-Wrapping Shell.md](Design Docs/49-Wrapping Shell.md)

- Add timer thread for guaranteed continuous rendering when idle.
- Per-monitor frame pacing (Mailbox present mode + per-window timing).
- Triple-buffered shared textures for decoupled render thread.
- Blitz CSS Grid layout not fully working (nodes menu squished at larger window sizes) — monitor Blitz progress.

---

## From [51-Blackboard UI.md](Design Docs/51-Blackboard UI.md)

- Blackboard reactivity hack should be replaced when the variable system is redesigned.
- Color picker currently only edits RGB, no alpha slider.
- No drag-based number editing (like ImGui) — just text inputs for now.
- Enum uses click-to-cycle; should become a proper dropdown when Blitz supports `<select>`.

---

## From [54-wgpu Integration in Dioxus Desktop.md](Design Docs/54-wgpu Integration in Dioxus Desktop.md)

- **Surface compatibility on multi-GPU systems**: Adapter chosen with `compatible_surface: None`, may pick the wrong GPU on systems with integrated + discrete. Should check `surface.get_capabilities(&adapter)` after creating each surface and fall back to a separate device if incompatible.
- **Render thread serialization**: Both render threads lock the same `Arc<Mutex<Runtime>>`. In production, consider per-window Runtimes or a lock-free rendering approach.
- **Resize lag on output window**: Resize events go main thread → channel → render thread; render thread may be blocked on Fifo when the message arrives. Acceptable for now.

---

## From [55-Variable System Refactor.md](Design Docs/55-Variable System Refactor.md)

- Date variable should be a proper type too.
- Variable IDs for ISF INPUTS should use LABEL instead of NAME for nicer OSC names.
- Handle duplicate variable IDs properly (silently rename with unique suffix).
- Clear variables when switching shader? (currently system vars are preserved, ISF vars are re-registered).

---

## From [56-Switcher Node.md](Design Docs/56-Switcher Node.md)

- **Version optimization**: Hash `active_subgraph_index + active scene's output version` instead of `AlwaysChanges`.
- **Transitions**: Currently cut-only. Transition effects (hardware blending or shader-based) need a transition subgraph that takes two Images and a Percentage.
- **Thumbnails**: Scene cards should show a preview thumbnail (render at small resolution).
- **Snapshot Tests**: Should evolve to allow testing not only ISFs, but any project / runtime graph (testing the Switcher feature).
- **Graph outputs are not settled**: Currently `output_node_index` lives inside `RuntimeGraphDesc` and `execute_graph()` returns `Option<RuntimeData>`. But graphs could have 0 outputs (side-effect graphs, e.g. Lua updating Blackboard variables), 1 output (current), or multiple outputs (e.g. image + depth, multiple output windows). Points toward decoupling outputs from the graph: `output_node_index` should probably live outside `RuntimeGraphDesc`, with the caller specifying which node(s) to read from after execution.

---

## From [58-ISF Audio.md](Design Docs/58-ISF Audio.md)

- **Audio library** (like `ImageLibrary`) for deduplication when multiple ISF inputs share a source.
- **Audio from files** — the `RtnAudioInput` node name is deliberately source-agnostic.
- Make sure multibuffer data is cheap to copy (or at least reuse buffer/memory nicely).
- Test with 2-channel audio — the audio.fs shader should show both waveforms.

---

## From [59-PerChannel Decorator Node.md](Design Docs/59-PerChannel Decorator Node.md)

### Pure Node Inputs

The swap-input approach is a workaround: nodes read inputs from `ctx.node_outputs[index]` rather than receiving them explicitly. A future refactor could make all RuntimeNodes receive inputs as `execute(inputs: &[&RuntimeData], ctx)`, which would:
- Make PerChannel trivial (pass channel data directly).
- Enable subgraph input pins (e.g. a Transition subgraph in the Switcher receiving 2 images + a percentage).
- Potentially resolve the ExecutionContext/SharedContext split.

RenderPass already declares all its deps in `nodes_we_depend_on()` so this is feasible.

---

## From [60-MIDI Controller.md](Design Docs/60-MIDI Controller.md)

- **Controller remapping UI**: To re-map all the learned MIDI associations (e.g. reuse an existing project with a different controller, save/switch between the two).
- **Velocity-based mapping**: Note velocity could be used as a continuous value source (e.g. drums controlling intensity).
- **MIDI output**: Send LED feedback to controllers (e.g. Launchpad button colors reflecting active scene).
- **Per-device filtering**: Currently two identical controllers share mappings; add disambiguation if needed.
- **Button value picker UI**: When learning a button with `value_to_set: None`, show a UI to choose what value to set instead of ignoring the event.
- **Remove `VariableData::hash_data`**: Only keep `Variable::hash_data()` to avoid accidentally hashing enums without metadata. Blocked by internal variables using `VariableData` directly.

---

## From [61-Surface Color Space Handling.md](Design Docs/61-Surface Color Space Handling.md)

- **Per-node color space tracking**: When we add nodes that work in linear space, `RtnRenderPassDesc` should carry a `ColorSpace` field so the runtime can tag `ImageData` correctly and the blit can auto-detect instead of relying on a hardcoded `true`.
- **`ColorSpace` location**: Currently lives in `runtime::image_data`; should eventually move to `runtime_desc` so the compiler can set it on descriptors.
- **Loaded images**: Use `Rgba8UnormSrgb` which hardware-decodes to linear on read. If ISF shaders expect sRGB inputs, this is incorrect — but separate from surface display.

---

## From [62-Lock Contention and Image Preloading.md](Design Docs/62-Lock Contention and Image Preloading.md)

- **Hot-reloaded images**: `RtnLoadImage` has an `is_hot_reloaded` flag but it's not wired up. When wired, the node cache should be invalidated on file change (file watcher + version bump).
- **Blackboard writes during render**: Currently `render()` takes `&dyn VariableStore` (read-only), so the clone approach works. If render ever needs to write variables, we'd need a different strategy.
- **Background graph creation**: `set_runtime_graph()` still holds the Runtime lock during graph creation (shader compilation, pipeline creation, image preloading). For truly non-blocking scene addition, graph creation could happen in a background thread with the result swapped in atomically.

---

## From [63-Volume Node and FloatNumber.md](Design Docs/63-Volume Node and FloatNumber.md)

- Uploading volume as a uniform buffer instead of a 1-pixel texture would be more efficient. The `FloatNumber` type enables this path without changing the Volume node itself.

---

## From [64-Output System.md](Design Docs/64-Output System.md)

Not yet implemented:
- Custom framerate / AsFastAsPossible (enum variants exist, not wired to present mode yet)
- Size constraints (ForceSize / ForceAspectRatio — config exists, not applied to render size yet)
- Right-click context menu on output windows
- Multiple previews (one per output)
- Suboutputs / "Mimic" (lightweight outputs reusing a parent's texture)
- Display mapping (multiple outputs tiling a big image)
- "Screen" output type (maybe this mode is a bad idea?)

---

## From [65-NDI Output.md](Design Docs/65-NDI Output.md)

- NDI sender name change requires recreating the sender (currently ignored in `UpdateConfig`).
- The macOS and Linux NDI discovery paths are untested.
- Double-buffered async readback could further reduce latency (submit copy for frame N, read frame N-1's result concurrently with rendering frame N+1).

---

## From [66-Project Save-Load.md](Design Docs/66-Project Save-Load.md)

- **Scene removal**: `SCENE_PATHS` is updated on add but no removal UI yet. When implemented, must sync `SCENE_PATHS`.
- **Multiple project files / "Save As"**: Currently hardcoded to one file. Add file picker later.
- **Graph persistence**: The visual node graph (`Graph` struct) isn't saved because it has no content yet. Will need saving when the node editor is populated.
- **Error reporting**: Load failures (missing ISF files, corrupt save) are logged via `tracing::warn` but not shown in the UI message console.
- **Version migration**: `ProjectData.version` is checked on load. Future schema changes can add migration logic keyed on version number.

---

## From [67-Time and FrameIndex Variable Types.md](Design Docs/67-Time and FrameIndex Variable Types.md)

- `VariableField::Date(DateField::Year)` etc. for extracting date components.
- Timestep UI widget to switch between Realtime and FixedTimestep in the blackboard panel.

---

## From [68-Video Playback Node.md](Design Docs/68-Video Playback Node.md)

- Seeking support (currently only sequential decoding with seek-to-start for looping).
- Hot reload on file change.
- Audio track extraction.
- Hardware-accelerated decoding.

---

## From [69-Python and Lua Nodes.md](Design Docs/69-Python and Lua Nodes.md)

### Phased plan

**Phase 1 — Lua/Rhai sketch nodes (no upstream work):**
1. Spike both `mlua` and Rhai with a minimal node and pick a winner. Document in a follow-up design doc.
2. Implement a 2D immediate-mode batcher in Rust on top of wgpu, producing into a `PooledTexture`. Reference libprocessing for primitives.
3. Define the smallest viable Processing API surface: `setup`/`draw`, `background`, `fill`, `stroke`, `noStroke`/`noFill`, `circle`, `ellipse`, `rect`, `line`, `triangle`, `point`, `width`/`height`, `frameCount`. Add transforms, text, image blitting, bezier curves in a follow-up.
4. Image inputs come in as a script-side userdata that `image(input, x, y)` blits via `as_gpu_texture` — no readback.
5. Editor: load `.lua` / `.rhai` files as user nodes; surface script errors through `Result`.

**Phase 2 — Python CPU nodes:**
1. Embed PyO3 (`auto-initialize` feature). Decide redistribution story (`python-build-standalone` vs system Python).
2. `#[pyclass] ImageBuffer` exposing `__buffer__` for zero-copy NumPy views over `Vec<u8>` payload.
3. `RtnPythonScript` (`NodeKind::Cpu`), shaped like `RtnVideoPlayer`. Inputs via `ImageData::to_cpu_image_rgba8`; output via `ImageData::from_cpu`.
4. `.py` user node: parse a JSON header (ISF analogue) declaring inputs/outputs.
5. Pin to RGBA8 sRGB in v1.

**Phase 3 — Python dependency management:** Per-node venv in a Coollab-managed cache directory, mirroring TouchDesigner's `tdpyenvmanager`. Whitelist + warning UI for unknown packages. "Missing module → install X?" flow.

**Phase 4 — GPU-resident Python (wgpu upstream PRs):**
1. wgpu PR — external memory for textures and buffers. Vulkan / D3D12 (defer Metal).
2. wgpu PR — external semaphores (Vulkan / D3D12).
3. Python-side import shim — small extension calling `cudaImportExternalMemory` / `cudaImportExternalSemaphore`, returning a `torch.Tensor`.
4. Coollab integration — `RtnPythonScript` gains a `gpu` mode; runtime allocates with `SHARED` flag, exports handle, syncs via shared semaphore.
5. Fallback discipline — keep Phase 2 path always available (no CUDA / Metal → readback, not hard error).
Risk: high. CUDA-only, no macOS.

**Phase 5 — Process isolation (optional):** Move Phase 2 to a subprocess with shared-memory CPU buffers. Only if Python C extensions prove unstable in practice (OpenCV is a frequent offender).

### Open questions

- mlua vs Rhai — pending spike (Phase 1 step 1).
- Sketch sandboxing scope — what exactly do we forbid (filesystem, network, infinite loops, `os.exit`)? Decide before shipping marketplace nodes.
- Float / HDR formats — v1 pins to RGBA8 sRGB; revisit when a use case appears.
- Subprocess vs embedded Python — embedded for v1; revisit if extensions prove unstable.

### Out of scope (now)

- Web / WASM Python or Lua.
- Sandboxing untrusted Python comprehensively.
- ROCm/HIP for Phase 4 (CUDA-only).
- Metal external memory for Phase 4.

### mlua vs Rhai (deferred to spike)

Both are viable. Decision factors:

|  | mlua (Lua / LuaJIT) | Rhai |
|---|---|---|
| Familiarity for creative coders | Higher (Processing/p5 audience) | Lower |
| Embedding ergonomics | C FFI under the hood; mature | Pure Rust; simpler |
| Sandboxing | `set_safeenv` / custom env | Built-in primitives, stronger |
| Per-call overhead | LuaJIT very fast | Slower than LuaJIT, fine for 60fps |
| Binary size | LuaJIT ~1.5 MB | Pure Rust, smaller |

Decided to spike both before committing — write a tiny `circle(x, y, r)` node in each, compare ergonomics and per-frame call overhead with ~1000 draw calls.
