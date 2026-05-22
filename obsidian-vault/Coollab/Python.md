We need to support [[Python]] to integrate [[Stream Diffusion]], [[OpenCV]], [[MediaPipe]], etc. ([[Generative AI]])

Don't embed the interpreter in the exe to save size on each download of each version of Coollab

Parse the node file to see which module are needed, and if they are not installed in the user's machine, prompt to accept that we install them automatically (we can whitelist some of the most well known, but if an unknown package needs to be installed we need to warn the user that it could be very dangerous)

[[Security]] will be a lot harder with Python

If a Python node fails to run, show the [[Error Message]], and suggest to upgrade the version of Python or the version of each dependency.

Maybe there is no need to parse the Python to find the imports, maybe the error returned by [[PyO3]] is an explicit enum telling us which module is missing.

> PB: how to run the Python on the web? And if exporting a project, how to make sure the computer which will run it will have all the dependencies? Maybe we need to support both Python and Lua, and keep Python for the big dependencies, and all the basic nodes are in Lua.

Python is good for Internet access (which is unsafe so we don't want to give access to that in Lua), and big dependencies.
And so [[Lua]] can stay the small simple math operations, we completely forbid having any deps in Lua (except maybe for some standard default ones, but you can't add your own), prevent internet or filesystem access. We incentivize people to write in Lua whenever possible because those nodes will not have security warnings when installing them. ([[Marketplace node verification]])

## Dependency management

[Article about how TouchDesigner does it](https://derivative.ca/community-post/introducing-touchdesigner-python-environment-manager-tdpyenvmanager/72024)

[Article](https://derivative.ca/community-post/real-time-magic-integrating-touchdesigner-and-onnx-models/69856) about integrating [[Generative AI]] in TouchDesigner: they had a few problems like NumPy version mismatch. We probably won't have that problem if every node declares it's own dependencies and they get installed if needed and it runs in a separate Python context.

## Followups from [67-Python and Lua Nodes](../../post-mortems/67-Python%20and%20Lua%20Nodes.md)

The PM commits to the architecture (embedded PyO3, CPU node shaped like RtnVideoPlayer, RGBA8 sRGB v1) but most of the work is unshipped. Plan:

### Phase 2 - Python CPU nodes
- Embed PyO3 (`auto-initialize` feature). Decide redistribution story (`python-build-standalone` ~30 MB redistributable, vs system Python).
- `#[pyclass] ImageBuffer` exposing `__buffer__` for zero-copy NumPy views over the `Vec<u8>` payload.
- `RtnPythonScript` (`NodeKind::Cpu`), shaped like `RtnVideoPlayer`. Inputs via `ImageData::to_cpu_image_rgba8`; output via `ImageData::from_cpu`.
- Compiler-side `.py` user node: parse a JSON header (analogue to ISF's header) declaring inputs/outputs. Wire into the existing user-node pipeline.
- Pin to RGBA8 sRGB in v1 - same format as the existing readback path.

Net cost per Python node: 0 GPU<->CPU copies if all neighbours are CPU; 1 readback on a GPU input, 1 upload on a GPU consumer. ~1-2 ms each at 1080p RGBA8.

### Phase 3 - Python dependency management
Per-node venv in a Coollab-managed cache directory, mirroring TouchDesigner's `tdpyenvmanager` flow described above. Whitelist + warning UI for unknown packages. Error-surface "missing module -> install X?" flow.

### Phase 4 - GPU-resident Python (wgpu upstream PRs)
For PyTorch / CuPy / Stream Diffusion / GenAI nodes that must operate on the same GPU memory wgpu wrote, no readback. Only worth doing once Phases 2-3 prove the integration shape.

Steps:
- wgpu PR - external memory for textures and buffers. Add an opt-in usage flag, expose `Texture::export_handle() -> ExternalHandle`. Backends: Vulkan (`VK_KHR_external_memory_win32` / `_fd`), D3D12 (`CreateSharedHandle`). Defer Metal.
- wgpu PR - external semaphores. Same pattern (Vulkan `VK_KHR_external_semaphore_*`, D3D12 `ID3D12Fence::CreateSharedHandle`). Required to avoid races between wgpu and CUDA on shared memory.
- Python-side import shim. Small extension (Rust + PyO3 + maturin, or `cuda-python`) calling `cudaImportExternalMemory` / `cudaImportExternalSemaphore`, returning a `torch.Tensor` viewing the imported memory.
- Coollab integration. `RtnPythonScript` gains a `gpu` mode; when the script declares "I want GPU input," runtime allocates with `SHARED` flag, exports handle, hands to Python, syncs via shared semaphore.
- Fallback discipline. Keep Phase 2 path always available - script wanting GPU on Metal / no CUDA -> fall back to readback path, not a hard error.

Risk: high. Significant upstream work (multi-PR dialogue with wgpu maintainers), CUDA-only, no macOS. Worth it for the GenAI use case.

### Phase 5 - Process isolation (optional)
If a Python C extension crashes (OpenCV is a frequent offender), it currently takes Coollab down. Move Phase 2 to a subprocess with shared-memory CPU buffers. Do this only if instability is observed in practice - not speculatively.

### Open questions
- Sketch sandboxing scope - what exactly do we forbid (filesystem, network, infinite loops, `os.exit`)? Decide before shipping marketplace nodes ([[Marketplace node verification]]).
- Float / HDR formats - v1 pins to RGBA8 sRGB; revisit when a use case appears?
- Subprocess vs embedded Python - embedded for v1; revisit if extensions prove unstable?

### Out of scope (now)
- Web / WASM Python.
- Sandboxing untrusted Python comprehensively (acknowledged-hard problem).
- ROCm/HIP for Phase 4 (CUDA-only).
- Metal external memory for Phase 4.