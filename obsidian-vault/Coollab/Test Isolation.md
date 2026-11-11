Tests in one run share a single wgpu device, so one test's GPU error can be reported as a *different* test's failure. Found while running the suite on the `3d-renderer` branch.

- `more_spheres-isf-generator` fails in the full suite with "Failed to render: wgpu uncaptured error: Validation Error", but passes in 1.32s on its own (`cargo run -p tests -- --test more_spheres`). Alphabetically it sits among models tests that emit real validation errors (`Texture with 'PooledTexture 360' label is invalid`; `In Device::create_bind_group, label = 'MipmapGenerator::bind_group', TextureView with '' label is invalid`).
- Mechanism: `WgpuContext` holds one `uncaptured_error: Arc<Mutex<Option<String>>>` for the whole device, shared by every test in a run. `Executor::render` deliberately checks it at the *start* of a frame to catch errors left over from the previous one - which is exactly what makes test N's leak surface as test N+1's failure. Being an `Option`, a second error also overwrites the first, so the reported error isn't even reliably the first one.
- Two candidate causes for `more_spheres` specifically, and they weren't cheap to distinguish - the shared slot is what blocks the diagnosis:
	- it inherits a neighbour's leaked error, or
	- texture-pool pressure from the heavy models tests makes it produce its own error?

## Ideas

- Clear the uncaptured slot between tests in the runner, so a leak can only ever fail its own test. Cheapest, and turns a misattributed failure into an honest one - but it hides the leak entirely unless the runner also reports whatever it discarded.
- One device per test. Real isolation, but slow, and it may change what the tests actually exercise (pool reuse across tests is itself under test, in a sense).
- Make the slot a `Vec` instead of an `Option`, so every error in a frame is reported rather than the last one winning.
- Chase the underlying defect instead: a `PooledTexture` used after invalidation, and `MipmapGenerator::bind_group` built on an invalid `TextureView`, both on the models path. This is the actual bug - the isolation problem is only what makes it hard to attribute. See [[3D Renderer]], and the models-suite items under "merge into main" in `Roadmap Dev.md`.

`150-Encoder Submit Error Scope.md` narrowed the leak surface (command-encoder errors are captured at their flush now), but resource-creation errors like the `MipmapGenerator::bind_group` one still route to the uncaptured handler, so the leak stands. Related: [[Snapshot tests, compare images]], [[Error Logging]], [[Image Data]].
- Should graph tests write their shaders in WGSL, ISF and Shadertoy only appearing in the tests of those formats? A graph test then only goes through what it tests plus what the runtime runs, so an ISF regression no longer fails `aliased_image_copy`, `depth_buffer` and `gbuffer` (through `DtnSideBySide`) or `state_difference`. Against: GLSL is quicker to write and read, and the moving disks of `state_delay` / `state_difference` need `iFrame`, which WGSL gets only once [[Pin Semantic]]'s roles exist. Leaning yes, with the helper node from [[Shader Node]].
