# GPU Captures

*2026 November 14*

Looking at what the GPU actually did - the calls of a frame, a pass's inputs, a texture's pixels - meant pressing RenderDoc's F12, which captures whatever frame comes next, egui's paint included, with no way to pick the frame or to script it. Now `GpuDevice::start_capture` returns a guard that captures until ended, the tests app's `--capture` captures each frame a test compares, and the editor's `gpu.capture_frames` captures the preview's next frames, each in a capture of its own, over MCP like any command. Stage E of the profiling plan; `guidelines/profiling.md` says how to use them.

## Alternatives considered

**A guard, vs a closure around the captured work.** The plan had `GpuDevice::capture(|| ...)`, whose shape pairs the start and the stop. But the editor's capture spans several editor frames - the preview's step and render of each - which no closure can wrap. A guard pairs them just as well: `GpuCapture::end` waits for the GPU, which a debugger wants done with the work it captured, then stops the capture, and dropping it does the same with the wait's failure unreported. wgpu forbids a second capture while one runs: a process-wide flag refuses it, so the `unsafe` contract holds by construction, and clippy refuses wgpu's raw start and stop elsewhere. The guard records its device's generation: a capture across a device loss holds the lost device's work, so the editor fails it rather than answer with frames it does not hold. The wait blocks the UI thread, deliberately: a debugging tool, never in a user's frame.

**Frames from now, vs the preview's frame index.** The plan's `at_frame` named a preview frame index to start at, but a simulation keeps no frame index of its own - the graph's `FrameIndex` variable is a value it reads, which a restart resets. `frames_from_now` counts the preview's own frames, which is what a client means by "after the animation has settled".

**A capture per frame, vs `count` frames in one capture.** The editor shares its device with egui, so one capture spanning several preview frames would hold the editor's paint and presents between them. A capture records what each resource held when it began, so a single frame's capture already shows what it read of the frame before: `count` frames make `count` captures. The answer says how many ops the captured frames ran, since a static graph's frames run none and capture nothing.

**The preview only, for now.** The plan also had a capture of "the next export". An export renders on the Gpu lane as a task of its own, so capturing it means hooking the export, not the preview's frame; nobody has needed it yet. Captures of an export are left to a `TODO` when it is wanted.

**Each compared frame, vs a range of frames, in the tests app.** `--capture-frame` and `--capture-count` would have needed their own bookkeeping in the frame loop. A test's variant already lists the frames it compares, and a variant with consecutive frames covers the "frame N reads frame N-1" case: `--capture` captures each compared frame, its readback left out, one capture per frame.

**Detecting the debugger before asking for a capture.** wgpu takes a capture only when RenderDoc launched the process (it looks for `renderdoc.dll` already loaded, when the device is created) and only in a debug build (wgpu-hal loads RenderDoc under `debug_assertions` alone), and silently does nothing otherwise. The runtime asks the same questions, once per process - the build, the module loaded on Windows, `/proc/self/maps` on Linux, `MTL_CAPTURE_ENABLED` for Xcode (unverified) - so `gpu.capture_frames` is unavailable, with the fix, rather than answering with a capture that never happened. So the shipped editor cannot capture: a user's report carries no capture, and a dev reproduces it in a debug build.

**Captures read as XML.** `renderdoccmd convert -c xml` writes every call of a capture as XML: an agent can read which draws and copies a frame made, and the debug labels of its passes, without RenderDoc's UI.
