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
2. **Reuse the existing GPU<->CPU plumbing.** `ImageData::to_cpu_image_rgba8` and `submit_readback` (in [image_data/readback.rs](../src/packages/runtime/src/image_data/readback.rs)) already do the readback; `as_gpu_texture` does the upload. Used today by `RtnVideoPlayer`. Script nodes hook into the same path.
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

### mlua vs Rhai

Both are viable. Decided to spike both before committing. Comparison table and spike plan live in `Obsidian-Vault/Coollab/Sketch Node.md`.

## Decision

**Path: reimplement a Processing/p5-style API on Coollab's existing wgpu stack**, with a sandboxed scripting language (Lua or Rhai) embedded directly. No Love2D, no Bevy, no subprocess.

**Two separate node families** sharing infrastructure:
- `RtnSketch` (`NodeKind::Gpu`) - sandboxed sketch language, draws via Processing-style primitives backed by a Coollab-native wgpu batcher. Output: `ImageData::from_gpu`.
- `RtnPythonScript` (`NodeKind::Cpu`) - embedded PyO3, gets/produces CPU images via the buffer-protocol wrapper. Output: `ImageData::from_cpu`.

L5 source compatibility is **not a goal**. "Familiar API" (function names that mirror Processing/p5 closely enough that L5 sketches port with light edits) is sufficient.

The phased plan, open questions, and out-of-scope items live in `Obsidian-Vault/Coollab/Python.md` and `Obsidian-Vault/Coollab/Sketch Node.md` (forward-looking).
