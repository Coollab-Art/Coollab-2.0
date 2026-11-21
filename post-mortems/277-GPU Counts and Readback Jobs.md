# GPU Counts and Readback Jobs

*2026 November 21*

A particle pool's alive count is only known on the GPU, where atomics append survivors and births. Step 6a of the particle plan gave the runtime what a column counted there needs: a count that may live on the GPU, buffers whose length is such a count, indirect dispatch and draw, and a readback that runs as a job of the pull.

## Alternatives considered

**A column's length on the GPU, vs a capacity-length column with an alive mask, vs a count read back a frame late.** A mask leaks: every consumer must respect it. A count read back lies: it is a frame or two behind the data it describes. So `BufferData`'s length is `Length::Known(usize)` or `Length::OnGpu { count, capacity }`, the count a `u32` in a GPU buffer and the capacity what a shader may index. A Table's columns share one length by holding the same count buffer.

**A count a data type of its own (`Data::Count`, `DtyCount`), vs an Integer, vs a pass pin naming the buffer whose length is the count.** An Integer is a CPU value: a count only the GPU knows can't become one without a readback. A pin naming a buffer would make every count need one, and an animated range has none. `Data::Count` is `Known(u32)` or `OnGpu(GpuCount)`: compute invocation counts and render vertex and instance ends take one, an Integer converts to it implicitly (`insert_conversions`), and nothing converts back but `DtnReadBack`. The op divides by the workgroup size itself, on the CPU for a known count and in a one-invocation kernel writing the indirect arguments for one on the GPU, replacing the math-expression chain `DtnAllInOneComputePass` built.

**CPU ops refusing a count on the GPU, vs reading it back implicitly.** Reading back implicitly would make every CPU op a job and duplicate `DtnReadBack`, and a blocking wait is forbidden on the UI thread. A CPU reader of a GPU-counted buffer is refused (`BufferData::known_len`), and a graph reads back explicitly where it means to.

**A readback a job of the pull, kept one in flight, vs a `PendingReadback` outside the pull.** `228-Async Ops as Jobs.md` kept GPU readbacks outside the pull; a particle system's growth and its `finished` event need one inside a step, deterministic for an export. `OpReadBack` is a job op (`JobWork::ReadBack`), so the evaluation modes decide: `Await` (exports, tests) waits for this step's, `Live` never blocks. A readback's key moves every step, so the existing stand-in - the op's previous output under its key - never found a finished one, and `Live` would have shown the placeholder forever. `CallMemory` now remembers the last started and last done jobs: under `Live` the stand-in is the newest done readback, and a job op declares its succession (`ExecuteJob::succession`, `StartAtOnce` or `OneInFlight`) so a readback starts no new job while the last one runs. Before its first readback, it shows a placeholder: an empty buffer in its column's encoding, or a zero count.
