# Python and Lua Nodes

*2026 April 25*

## Goal

Support nodes whose logic is written in a scripting language, so users can:
- Write effects with libraries that have no good Rust equivalent (NumPy, OpenCV, Pillow, MediaPipe, Stream Diffusion, generative AI) - **Python**
- Write small sandboxed sketches in a Processing/p5-style API - **Lua or Rhai**

The blocking question this doc addresses: **how does image data move between wgpu and the script side, ideally without copying.**

## Texture sharing - what's actually achievable

True zero-copy GPU<->scripting-language sharing with wgpu is **not practical in 2026**:

- wgpu's safe API does not expose external memory handles. To bridge wgpu textures to CUDA / PyTorch / CuPy tensors you have to drop into `wgpu_hal::as_hal()` and use `VK_KHR_external_memory_*` (Vulkan) or DXGI shared handles (D3D12). No public examples exist for wgpu specifically. Platform-specific (no macOS), unsafe, brittle.
- Discrete-GPU VRAM isn't CPU-addressable, so any path that hands bytes to a CPU library (NumPy, OpenCV, Pillow) requires a GPU->CPU copy.

What **is** achievable, and what we will rely on:

1. **Zero copy at the Rust<->script boundary.** A Rust struct exposing Python's buffer protocol (PyO3) or a userdata in Lua/Rhai backed by a `Vec<u8>` lets `numpy.asarray(buf)` (Python) or `image:pixels()` (Lua) view the same memory without copying.
2. **Reuse the existing GPU<->CPU plumbing.** `ImageData::to_cpu_image_rgba8` and `submit_readback` (in [image_data.rs](../../../src/packages/runtime/src/image_data.rs)) already do the readback; `as_gpu_texture` does the upload. Used today by `RtnVideoPlayer`. Script nodes hook into the same path.
3. **Consecutive CPU nodes never bounce through the GPU.** `ImageData::from_cpu` defers GPU upload until a GPU node consumes the output, so a chain of CPU/Python nodes stays on CPU end-to-end.

**Net cost per script node:**
- 0 GPU<->CPU copies if all neighbours are CPU nodes.
- 1 readback if any input is on GPU, 1 upload if any consumer is on GPU.
- ~1-2 ms each at 1080p RGBA8 - same shape as `RtnVideoPlayer` already pays.

## Library survey

### L5 (rejected as a dependency)

[L5](https://l5lua.org) is a Processing/p5-style API in Lua, but it is **built on Love2D** and per its own docs *"not designed as an embeddable library for existing applications."* Embedding would force a subprocess + IPC + readback per frame, two graphics contexts in one process, ~6 MB of bundled runtime per platform. Not worth it.

### libprocessing (rejected as a dependency, useful as a reference)

[libprocessing](https://github.com/processing/libprocessing) is Rust + Bevy + wgpu - same stack on the surface - but it's built on Bevy, which owns the main loop, render graph, ECS, and scheduler. Calling `circle()` spawns Bevy entities; not directly usable as a draw call into our texture.

Also "very nascent" per the project's own README (43 stars, 42 open issues, 3 releases as of 2026-04-25). Betting Coollab's scripting story on it is premature.

**Useful as reference code** for individual primitives - geometry tessellation, bezier evaluation, text layout - to inform our own implementation. Revisit dependency status if libprocessing matures and offers a non-Bevy embed path.

### Love2D / Bevy (rejected for embedding)

Both are application frameworks that own the main loop. Embedding either inside Coollab is a large project with no payoff that the library survey above doesn't already cover.

### PyO3 + numpy buffer protocol (chosen for Python)

Mature, used in production by Polars / Ruff / HuggingFace tokenizers. Embedded interpreter is what makes the buffer-protocol zero-copy work. Subprocess Python is reserved as a future option for crash isolation only.

`Python.md` argues for an external interpreter "to save download size." Re-evaluating: `python-build-standalone` ships a redistributable interpreter at ~30 MB, paid once per install (not per Coollab update if we package separately). Embedded wins for now; subprocess can be revisited later.

### mlua vs Rhai (deferred to spike)

Both are viable. Decision factors:

|  | mlua (Lua / LuaJIT) | Rhai |
|---|---|---|
| Familiarity for creative coders | Higher (Processing/p5 audience) | Lower |
| Embedding ergonomics | C FFI under the hood; mature | Pure Rust; simpler |
| Sandboxing | `set_safeenv` / custom env | Built-in primitives, stronger |
| Per-call overhead | LuaJIT very fast | Slower than LuaJIT, fine for 60fps |
| Binary size | LuaJIT ~1.5 MB | Pure Rust, smaller |
| Mentioned in `CPU Nodes.md` | - | Yes (named candidate) |

**Decided to spike both** before committing - write a tiny `circle(x, y, r)` node in each, compare ergonomics and per-frame call overhead with ~1000 draw calls.

## Decision

**Path: reimplement a Processing/p5-style API on Coollab's existing wgpu stack**, with a sandboxed scripting language (Lua or Rhai) embedded directly. No Love2D, no Bevy, no subprocess.

**Two separate node families** sharing infrastructure:
- `RtnSketch` (`NodeKind::Gpu`) - sandboxed sketch language, draws via Processing-style primitives backed by a Coollab-native wgpu batcher. Output: `ImageData::from_gpu`.
- `RtnPythonScript` (`NodeKind::Cpu`) - embedded PyO3, gets/produces CPU images via the buffer-protocol wrapper. Output: `ImageData::from_cpu`.

L5 source compatibility is **not a goal**. "Familiar API" (function names that mirror Processing/p5 closely enough that L5 sketches port with light edits) is sufficient.

## Phased plan

### Phase 1 - Lua/Rhai sketch nodes (no upstream work)

1. Spike both `mlua` and Rhai with a minimal node and pick a winner. Document in a follow-up post-mortem.
2. Implement a 2D immediate-mode batcher in Rust on top of wgpu, producing into a `PooledTexture`. Reference libprocessing for individual primitive implementations.
3. Define the smallest viable Processing API surface: `setup`/`draw`, `background`, `fill`, `stroke`, `noStroke`/`noFill`, `circle`, `ellipse`, `rect`, `line`, `triangle`, `point`, `width`/`height`, `frameCount`. Add transforms (`translate`/`rotate`/`scale`/`pushMatrix`/`popMatrix`), text, image blitting, bezier curves in a follow-up.
4. Image inputs come in as a script-side userdata that `image(input, x, y)` blits via `as_gpu_texture` - no readback in the chain.
5. Editor: load `.lua` / `.rhai` files as user nodes; surface script errors through the existing `Result` channel.

Risk: low. All pieces have precedents in this codebase.

### Phase 2 - Python CPU nodes

1. Embed PyO3 (`auto-initialize` feature). Decide redistribution story (`python-build-standalone` vs system Python).
2. `#[pyclass] ImageBuffer` exposing `__buffer__` for zero-copy NumPy views over the `Vec<u8>` payload.
3. `RtnPythonScript` (`NodeKind::Cpu`), shaped like `RtnVideoPlayer`. Inputs via `ImageData::to_cpu_image_rgba8`; output via `ImageData::from_cpu`.
4. Compiler-side `.py` user node: parse a JSON header (analogue to ISF's header) that declares inputs/outputs. Wire into the existing user-node pipeline.
5. Pin to RGBA8 sRGB in v1 - same format as the existing readback path.

Risk: low-medium. PyO3 is well-trodden; the integration shape mirrors `RtnVideoPlayer`.

### Phase 3 - Python dependency management

Per-node venv in a Coollab-managed cache directory, mirroring TouchDesigner's `tdpyenvmanager` flow described in `Python.md`. Whitelist + warning UI for unknown packages. Error-surface "missing module -> install X?" flow.

Risk: medium. UX-heavy; technical pieces (subprocess pip, venv activation in PyO3) are solved.

### Phase 4 - GPU-resident Python (wgpu upstream PRs)

For PyTorch / CuPy / Stream Diffusion / GenAI nodes that must operate on the same GPU memory wgpu wrote, no readback. Only worth doing once Phases 1-2 prove the integration shape.

Steps:

1. **wgpu PR - external memory for textures and buffers.** Add an opt-in usage flag, expose `Texture::export_handle() -> ExternalHandle`. Backends: Vulkan (`VK_KHR_external_memory_win32` / `_fd`), D3D12 (`CreateSharedHandle`). Defer Metal.
2. **wgpu PR - external semaphores.** Same pattern (Vulkan `VK_KHR_external_semaphore_*`, D3D12 `ID3D12Fence::CreateSharedHandle`). Required to avoid races between wgpu and CUDA on shared memory.
3. **Python-side import shim.** Small extension (Rust + PyO3 + maturin, or `cuda-python`) that calls `cudaImportExternalMemory` / `cudaImportExternalSemaphore` and returns a `torch.Tensor` viewing the imported memory.
4. **Coollab integration.** `RtnPythonScript` gains a `gpu` mode; when the script declares "I want GPU input," runtime allocates with `SHARED` flag, exports handle, hands to Python, syncs via shared semaphore.
5. **Fallback discipline.** Keep Phase 2 path always available - script wanting GPU on Metal / no CUDA -> fall back to readback path, not a hard error.

Risk: high. Significant upstream work (multi-PR dialogue with wgpu maintainers), CUDA-only, no macOS. Worth it for the GenAI use case.

### Phase 5 - Process isolation (optional)

If a Python C extension crashes (OpenCV is a frequent offender), it currently takes Coollab down. Move Phase 2 to a subprocess with shared-memory CPU buffers. Do this only if instability is observed in practice - not speculatively.

## Open questions

- **mlua vs Rhai** - pending spike (Phase 1 step 1).
- **Sketch sandboxing scope** - what exactly do we forbid (filesystem, network, infinite loops, `os.exit`)? Decide before shipping marketplace nodes.
- **Float / HDR formats** - v1 pins to RGBA8 sRGB; revisit when a use case appears.
- **Subprocess vs embedded Python** - embedded for v1; revisit if extensions prove unstable.

## Out of scope (now)

- Web / WASM Python or Lua.
- Sandboxing untrusted Python comprehensively (acknowledged-hard problem in `Python.md`).
- ROCm/HIP for Phase 4 (CUDA-only).
- Metal external memory for Phase 4.
