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


- **Phase 4: Per-monitor frame pacing**: Detect monitor refresh rates; mailbox present mode with per-window timing; fallback to threaded Fifo present for monitors that don't support mailbox.

---

## From [49-Wrapping Shell.md](Design Docs/49-Wrapping Shell.md)

- Add timer thread for guaranteed continuous rendering when idle.
- Per-monitor frame pacing (Mailbox present mode + per-window timing).
- Triple-buffered shared textures for decoupled render thread.
- Blitz CSS Grid layout not fully working (nodes menu squished at larger window sizes) — monitor Blitz progress.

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
- TimestepMode UI widget to switch between Realtime and Fixed in the blackboard panel.