# Instantiation Off the UI Thread

*2026 November 7*

*Status: implemented - step 2 of the runtime execution-model redesign (`216-Shared Runtime and Simulation.md` was step 1).*

Every shader module and pipeline used to be built at the first render after a recompile, on the UI thread: 100 ms and more for a big graph, seconds through DX12's shader compiler (`192-Task System.md` left it as a `TODO(Runtime)`). Now `RtFunction::new` builds them - every op that only creates a device object from constants - and the editor's compile task instantiates right after compiling, on the Cpu lane, through a `RuntimeHandle` the `Runtime` hands out. The UI thread installs a finished `Simulation`, and a shader the GPU rejects fails the compile task rather than the first frame.

## Alternatives considered

**A `RuntimeHandle` that simulates, vs. a bare clonable `GpuDevice`.** The vault's sketch cloned the device into the worker. Instantiation needs the audio leaser too, and will need the keyed store once step 3 lands, so the worker is handed one `RuntimeHandle { gpu, audio }` with `simulate`, named after Tokio's `Runtime::handle()`: the shareable part of the runtime, and the one place the list of what instantiation needs lives. `Runtime::simulate` is the handle's call on the current thread, so the tests app and an export change nothing. The `GpuDevice` exists all the same: the device, queue and adapter split out of `WgpuContext`, stamped with the device generation and clonable, which is what the execution contexts now hand ops (`ctx.gpu`), and which `catch_errors` and `submit` moved onto. `WgpuContext` keeps the surface and the error handlers.

**Warm-up through a throwaway execution context, vs. a device-only context for device-object ops.** A device-object op's `execute` takes the full `GpuContext` - texture pool, flat colors, variables - though it reads none of it. Giving those ops a narrower context would split the `Operation` trait in two for five ops, which step 3 reshapes anyway (`execute(&self)` against the store). So the warm-up runs the ordinary `execute_op`, shared with the frame's `execute`, inside a context built from empty defaults: no variables, no render size, fresh pools that stay empty. Which ops may run is an exhaustive match over `OperationDesc` (`creates_device_object_only`), so a new op kind has to say whether it belongs; which of them are constant follows from their inputs, in execution order.

**Installing a stale simulation and letting render refuse it, vs. refusing at install.** A compile task that outlives a device loss hands back a simulation built on the lost device. Refusing it at install would need the editor to compare generations itself; render already refuses with `DeviceLost` and re-simulates from the desc kept next to the simulation (216), so the editor installs whatever lands and the next frame corrects it. Device loss is rare enough that the extra UI-thread simulate is acceptable.

**`recursion_limit = "256"` in the editor, vs. hiding the simulation behind a trait object.** Handing a `Simulation` across the task boundary makes the editor prove it `Send`, which unfolds wgpu-core's types past the default limit, as `runtime` already found for its own reasons. Raising the limit is the fix the runtime uses; a `Box<dyn Any + Send>` would hide the type and buy nothing.
