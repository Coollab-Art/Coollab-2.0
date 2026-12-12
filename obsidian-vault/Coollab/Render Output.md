- [User request for TiXL](https://discord.com/channels/823853172619083816/1455380342214103181)

- TODO support multiple outputs (projector, preview, Spout, NDI, etc.)

- Every output receives exactly the size it asks for: the root graph reads a colour image over the render frame the driver gives as any node reads it, its Outside filling past it and a wider image cropped (`356-Root Read Over the Frame.md`), and fits any other image (`253-Root Fitted to the Render Size.md`). Choosing the policy per output (letterbox, crop, stretch) is deferred to the Sizes plan ([[Render Size]]).

- [ ] Need to handle several outputs:
	- [ ] each  can customize it's resolution and framerate and color & alpha spaces (nice for image export, or if a given screen needs specific color)
	- [ ] it can be a window, or spout, or a preview for the UI, or LEDs (send data over OSC / HTTP)

Maybe not a graph, just a simple view listing all the outputs and their params, with a + button to create a new output and choose it's type
![[Pasted image 20251106172358.png]]

Keep the command "Open output window", which would add a window to this config (calling the command several time opens several windows). Then we can right-click on a window to configure it (select which scene it shows, and basically all the same params that would be in the output config) (the right-click menu also shows "toggle fullscreen" (which can also be triggered by double-clicking) and "close window")

Use Mailbox mode when available (and a single thread to submit frames (actually i can even do that on main thread since it's not blocking at all!)), and fallback to vsync (+ 1 thread per window)

~~To get mouse position, we need to define a Main Output (which needs to be a window or a window region, can't be Spout) so that we know which window to make the coordinates relative to. Be default the Preview will be the Main Output, and once we create an output window it will switch to that.~~ EDIT: no, the mouse position can be different for each output: Window 1 runs the graph with the mouse coords relative to itself, and Window 2 runs the same graph, or a different graph, but with mouse position relative to itself too. Just Previews are a bit special, because we want them to perfectly match the output they are attached to. Maybe Previews are not configured in Output Config at all! By default there is 0 Output, so we just generate a preview attached to the current scene. And when creating an Output Window then the Preview attaches to it.
But this means that two output using the same graph will need to render it, since they have different mouse coordinates. But that would be the case most of the time anyways (different resolutions, or refresh rates, etc.). Maybe for the rare case where users really need to optimize and not render twice, they could explicitly create a "Mimic" output which just reuses the texture of another output. This way they guarantee that we will only render once, and don't need to bother setting the resolutions to match perfectly etc. And so on our side by default each output full renders its scene.

Option to make the window transparent?

- [ ] Display mapping: several outputs each take a part of a big image
	- [ ] Allow importing a reference photo to help placing the outputs relative to each other (eg a wall of TVs)
![[{272A52E9-DED6-4FB9-B627-92D45FA2A7A7}.png|204]]
![[{66B15207-F24D-48AF-B93F-32936CA60BE6}.png|331]]

- [ ] Both cases could be handled in the same UI: 
	- [ ] One big screen, many images
	- [ ] One big image, many screens
	 => A big 2D canvas with some rects that we can translate / scale / rotate (and for images we can also perspective warp), and both images and screen can also be masked to accommodate custom shapes
 - [ ] We also need a simple UI for the common case of 1 screen and 1 image. Would be nice if both UIs map to the same internal data and we can seamlessly switch between the two

When using several outputs (windows or spout), then show a preview for each in the UI (maybe cf the Nuvotion window: we see one rect for each output in a big recap window (also masks are drawn there): 
![[Pasted image 20260311162446.png]]
Dome output (360, dome master, equirectangular, etc.)

Tiled-rendering to export very big images that exceed the max texture size

When showing a transparent image, we shouldn't have the checkerboard background like in the editor

- [ ] Save output layout as preset to reuse (e.g. a preset for a given concert room with X screens)

## Followups from [19-Online ISF Shader Browser](../../post-mortems/19-Online%20ISF%20Shader%20Browser.md)

- **Phase 4: Per-monitor frame pacing**: Detect monitor refresh rates; mailbox present mode with per-window timing; fallback to threaded Fifo present for monitors that don't support mailbox.

## Followups from [48-Wrapping Shell](../../post-mortems/48-Wrapping%20Shell.md)

- Add timer thread for guaranteed continuous rendering when idle (about_to_wait only fires on event-loop wake; Blitz/Dioxus activity keeps it alive today, but a zero-input scenario would stall).
- Dynamic creation/destruction of output windows via `BlitzShellEvent::Embedder` custom events.
- Triple-buffered shared texture for decoupled render thread (render thread writes to `Arc<AtomicSwapTexture>`; output windows read latest completed frame independently, no locks on hot path, just atomic pointer swaps).
- Per-monitor frame pacing: detect monitor refresh rates; mailbox present mode (returns immediately, GPU shows latest at next vblank, no blocking) with per-window `request_redraw()` on a timer matching target framerate; fallback to threaded Fifo present for monitors that don't support mailbox.
- Blitz CSS Grid layout not fully working (nodes menu squished at larger window sizes) - monitor Blitz progress.

### Risks to monitor
- Blitz API stability: depends on Blitz's `View` internals which may change between versions. Pin the version, update deliberately.
- wgpu device sharing: one device drives all surfaces (UI + outputs). If one surface errors, it could poison the device. Use error scopes, handle device loss gracefully.
- Mailbox availability: not all drivers support it. Fallback to Fifo + per-window present threads adds complexity.

## Followups from [52-wgpu Integration in Dioxus Desktop](../../post-mortems/52-wgpu%20Integration%20in%20Dioxus%20Desktop.md)

- **Surface compatibility on multi-GPU systems**: Adapter chosen with `compatible_surface: None`, may pick the wrong GPU on systems with integrated + discrete. Should check `surface.get_capabilities(&adapter)` after creating each surface and fall back to a separate device if incompatible.
- **Render thread serialization**: Both render threads lock the same `Arc<Mutex<Runtime>>`. In production, consider per-window Runtimes or a lock-free rendering approach.
- **Resize lag on output window**: Resize events go main thread -> channel -> render thread; render thread may be blocked on Fifo when the message arrives. Acceptable for now.

## Followups from [62-Output System](../../post-mortems/62-Output%20System.md)

Not yet implemented:
- Custom framerate / AsFastAsPossible (enum variants exist, not wired to present mode yet)
- Size constraints (ForceSize / ForceAspectRatio - config exists, not applied to render size yet)
- Right-click context menu on output windows
- Multiple previews (one per output)
- Suboutputs / "Mimic" (lightweight outputs reusing a parent's texture)
- Display mapping (multiple outputs tiling a big image)
- "Screen" output type (maybe this mode is a bad idea?)
- Per-output render graph + variable store: each output owning its own `Simulation` and variable store so it can advance independently - or several outputs sharing one simulation, stepped once by one driver, each rendering it at its own vsync (the [[Runtime]] redesign's direction).
- When an output loop renders on its own thread, don't clone the whole [[Blackboard]] per frame to release its lock before rendering (the deleted dioxus loop did, `216-Shared Runtime and Simulation.md`; [[Performance]]): hold the guard across the render (lock ordering: Runtime first, then [[Blackboard]]), or snapshot an `Arc<Blackboard>` with `arc_swap`. Moot once each output owns its own [[Variable]] store (see bullet above).

## Followups from [63-NDI Output](../../post-mortems/63-NDI%20Output.md)

- NDI sender name change requires recreating the sender (currently ignored in `UpdateConfig`).
- The macOS and Linux NDI discovery paths are untested.
- Double-buffered async readback could further reduce latency (submit copy for frame N, read frame N-1's result concurrently with rendering frame N+1).

## Multi-window design sketch (framework-agnostic)

Salvaged from the deleted post-mortem 47-Multi-Window (it described the dead Dioxus/Blitz shell, but this part of the design carries over to a future egui multi-window implementation):

- Output windows are raw winit windows with a wgpu surface + `TextureBlitter` - no UI framework involved, whatever the editor uses.
- One render thread renders the scene once per frame, atomically swaps the result into a shared `latest_texture`, then notifies all output windows to redraw; each window just blits the latest texture to its surface on `RedrawRequested`.
- Window create/destroy is driven by custom user events sent through `EventLoopProxy` (the UI thread never touches winit windows directly).
- macOS requires the winit event loop on the main thread - rules out spawning the window/event loop on a background thread, so the editor's event loop must host the output windows.
## Frame loop / output manager, redesigned (from the [[Task]] system design)

- Design the output loop anew as a reusable package, from `63-NDI Output.md` and `62-Output System.md` (the dioxus prototype's `RenderLoop` is deleted, `216-Shared Runtime and Simulation.md`), since the [[Coollab Player]] needs it whether or not Play ([[Perform Mode]]) is a separate process.
	- One clock evaluates the graph once per tick, producing every output node at once. If each output rendered the graph at its own rate, stateful ops ([[Feedback]], simulations) would advance at different speeds.
	- Each output presents the *latest* frame at its own vsync: Mailbox where available, else a small present thread per output that only copies and presents. Ticks at the fastest output's rate, so no output is ever more than one frame behind (same conclusion as the LED-output bullet in [[Roadmap Dev]]).
	- Fixed-update nodes get their own clock, separate from the render clock (see [[Global Architecture]]).
	- Export is an output with an unbounded framerate (see [[Global Architecture]]), which is one more reason an export and Play can't run together: two clocks driving the same state.
	- The task system's GPU lane is polled by whichever thread owns the live submissions: the UI thread today, this render thread later, a Player process maybe. The [[Task]] system stays agnostic to that choice.
- Should Play run in a separate [[Coollab Player]] process? For: crash isolation, the OS preempts GPU work between processes (nothing inside one process can), and it is the exact code path of the standalone Player. Against: needs [[Serialization]] and serializable descs first, live edits during Play must cross a process boundary (losing immediacy), every asset and compiled shader is loaded twice, and MIDI ports are often exclusive to one process on Windows.
