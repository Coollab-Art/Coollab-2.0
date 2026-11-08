
- [ ] Pausing Time should also affect the webcams (and by default make the time play when creating a new project (and maybe a small icon on the preview window telling you that time is paused and this is why your webcam is not moving))

## Followups from [6-Uniform Buffer as RuntimeNode](../../post-mortems/6-Uniform%20Buffer%20as%20RuntimeNode.md)

- => NO to node-managed caching (each node deciding whether to re-run from `&mut self`): the executor keys every op centrally and pulls from the roots, `218-Keys and Pull Execution.md`.

## Followups from [8-Multipass ISF and Resource System](../../post-mortems/8-Multipass%20ISF%20and%20Resource%20System.md)

- **Content-preserving resize**: When the render size changes, an image state (an [[ISF]] persistent buffer) keeps its old-size image, read at the wrong size until rewritten. Could optionally upscale/downscale to preserve content.

## Code-quality followups



- `runtime::ndi` has no user left: only the deprecated `editor-dioxus` called it (`render_loop` went in `216-Shared Runtime and Simulation.md`). Native-only, dead until [[Render Output]] wires NDI into the [[Editor]]. Keep it as the starting point for that, or delete it and let that work start from `63-NDI Output.md`? (`utils::remove_files_if` is unused too.)

## One shared Runtime, executions owned by their callers

Direction set while designing the [[Task]] system, landed as far as instances go in `216-Shared Runtime and Simulation.md` (`Runtime::instantiate` -> `Simulation`, a device generation, audio leases). The keyed store landed with step 3 (`219-Cache Store.md`, `220-Memory Budget.md`); each caller owns its `Simulation`s and decides when to execute them (the preview, each [[Thumbnail]], each export, each test). The render loop and dispatching to several screens belong to the app (see [[Render Output]]), not the `Runtime`. Buys: an ISF's GPU objects compiled once and shared (cf. [[Pipeline Caching]]), one VRAM budget, parallel tests on one `Runtime`. Becomes urgent with [[Thumbnail]]s, which otherwise each need their own `Runtime`.

- Two threads instantiating the same shader at once want a pending marker so it is built once (`219-Cache Store.md`).
- Per-consumer memory policy (cf. [[Caching]]: the preview optimizes for speed, an export minimizes memory). A burst of thumbnails must not evict what the live output reuses every frame, so pooled resources carry an owner or a priority.
- Per-instance state (states, switcher, video players) stays in the instance.
- Who delivers GPU completions once there are several render loops (output windows on their own threads, as `runtime::render_loop` did for `editor-dioxus`): today the editor's frame calls `Runtime::poll_device` after the Gpu lane, because a `map_async` callback (every `PendingReadback`) only fires when some thread submits or polls the device, and a cached frame submits nothing (`192-Task System.md`). With one shared device, any loop's poll delivers every callback, so several loops make it easier, not harder - but which thread owns the Gpu lane, and whether the poll moves into the `Runtime` (one "reactor step" per frame of whoever renders), is decided with the shared `Runtime` itself. Until then the editor's one call stays.
- Planned together with the update/render split, IR mutation and the cache redesign: [[Runtime Redesign]].

## Execution-model redesign
- Planned in `C:\Users\fouch\.claude\plans\pasted-content-id-9750-context-calm-walrus.md` (outside the repo). Each step lands with its own post-mortem (`216-Shared Runtime and Simulation.md`, `217-Instantiation Off the UI Thread.md`); the section above is what step 1 implements.
	- Step 1: a shared `Runtime` holding only resources, a caller-owned `Simulation` (the preview, each export, each test), a device generation, an audio lease.
	- Step 3's leftovers:
		- A file nobody hashed (a linked asset, a path from a pin) is still read again by every new instance: a file-versions table the editor's watcher feeds, read by the key pass, would key it like a hashed one (`219-Cache Store.md`). The watcher today only checks that a linked file exists.
		- `Runtime::render` takes the variables from its caller, which must pass the ones the last step ran with (the editor's export reads the lane's blackboard for that). Should the `Simulation` keep the variables its last step ran with, and a render take none? Then a render reproduces its step by construction. With [[Pin Semantic]], time and the other roles become `evaluate` arguments, which may settle it differently (`223-Step and Render.md`). Decided with the [[Variable]] redesign, together with [[Pin Semantic]].
		- Priority between live and background consumers in a trim comes with the output windows: today every live simulation's working set is protected alike (`223-Step and Render.md`).
		- The budget's numbers (80% of the OS's budget, half the free RAM, 1 GiB without a number) are first guesses: measure on a scene that fills the GPU.
	- Step 4: 4a landed (`222-Flat Module.md`): the flat `Module`, calls through the executor, state in the `Simulation`, ops as plain data. 4b landed (`223-Step and Render.md`): `Runtime::step` and a pure `Runtime::render(&Simulation)`. Left: 4c, every scene compiled to a called function; state carried over a recompile (call sites from authored node ids, `TODO(Runtime)` at `CallPath`).
	- Step 5: mutation in the IR (SSA resources, in place when safe), the generic state node, compute passes that stop owning their targets - see [[Execution Model]] and [[Compute Shader]].
- `ExecutionPlan::publishes` answers two questions at once: whether an output is worth keeping across frames, and - since `225-Ownership and In-Place Writes.md` - whether something else may hold it, which forbids handing it over for an in-place write. A pass reading one more variable than its producer makes the producer's output publish, so the pass silently copies instead of writing in place. Split the two questions?
- An op's outputs have two shapes since `225-Ownership and In-Place Writes.md`: `KeyedOutputs` when kept (a root, the store) and `TransientOutputs` (one `Option<Data>` slot per output) while transient, because one output cannot be moved out of an index-aligned `Vec<Data>` without a placeholder. One shape with per-output slots?
- An in-place write needs two separate rules to line up: the writer gets the output handed over, and a pass-through op (a color attachment wrapping its image) is the sole holder only because its operand is dropped after its last reader. A reader between the pass-through op and the writer (an `ImageSize` of the image) keeps it alive, so the writer copies, and handing over at the last reader does not help (`225-Ownership and In-Place Writes.md`). The drop timing, or the op order, would have to take the downstream writer into account.
- `PooledTexture::is_uniquely_held` and `PooledBuffer::is_uniquely_held` repeat one logic on two types (`226-Compute Pins and Pass-Built Bind Groups.md`): one pooled-allocation trait?
- `TextureContext` is the frame's GPU context, used for buffers too since 5b (`StorageBufferData::into_writable` copies a buffer through it, `226-Compute Pins and Pass-Built Bind Groups.md`): rename it? The bind group memo stays deferred there too.
- `ColorSpace` says how the values are encoded for a CPU image, but is only a passive label on a GPU image, and `OpUninitializedImage`/`OpUninitializedDepth` label `LinearRgb` whatever their format (an `Srgb` image is stored raw in `Rgba8Unorm` by design, `default_texture_format`). What should a GPU image's color space mean (`226-Compute Pins and Pass-Built Bind Groups.md`)?
- `TextureContext` has no warning sink, so a lossy conversion is warned about by the op (`warn_if_narrowing`) before `into_writable` runs rather than where it converts: a context carrying warnings would let the conversion report itself.
- An `OpStateWrite`'s `next` is an untyped pin at run time: its type matches the state's declaration only because codegen checked it (`227-State Node.md`).
- A pull decided lazily from the outputs, instead of keys and statuses for every reachable op first (step 6 chose the latter, `228-Async Ops as Jobs.md`): one recursive function deciding each op when something needs it - no separate passes, and an op under a cache hit is never even keyed. What it costs: evaluation leaves index order, so releasing a transient after its last reader and handing an output to its last reader (`225-Ownership and In-Place Writes.md`) would count the readers still to come during the pull instead of reading them off the plan. Worth it if the passes grow, or keying every reachable op shows in a profile?
