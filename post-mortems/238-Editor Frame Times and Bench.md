# Editor Frame Times and Bench

*2026 November 14*

Nothing measured the editor's own work: what a frame of the UI costs, which task slice made it hitch, whether a gesture recompiles, what an idle editor allocates. Now every frame is timed phase by phase (`frame_times.rs`, the `profiler.frame_times` window, `profiler.read_frame_times`), a frame whose work passes 250 ms is reported as the UI frozen, a slow preview gets a quiet status naming its costliest node, editor tests check what the UI must never cost (`tests/ui_costs.rs`), and `cargo bench -p editor` times scenarios in a headless `TestEditor`. Stage G of the profiling plan; `guidelines/profiling.md` says how to use them.

## Alternatives considered

**The bench reaches `TestEditor` through a self dev-dependency, vs `required-features`.** The editor became a library and a thin binary, `TestEditor` and the bench code behind a `test-support` feature, so the shipped editor links neither `egui_kittest` nor `benchmark`. A `[[bench]]` with `required-features = ["test-support"]` makes every caller pass `--features test-support`, and an explicit `--bench benchmark` without it fails. A dev-dependency of the editor on itself with the feature (`editor = { path = ".", features = ["test-support"] }`) enables it for every test, bench and example build, and for none of the shipped binary's.

**Scenarios in the editor's library, typed, vs a bench outside driving commands as JSON.** From outside, the bench could only name commands by their JSON spelling, as an agent does, since the command types live in private modules. Inside the library, behind the same feature, a scenario builds its inputs with the commands' own types, which the compiler checks when they change.

~~**One CI step per bench, vs one `cargo bench --workspace --bench benchmark`.** Both benches are named `benchmark`, so one workspace invocation runs both, but with the same arguments, and the tests' `--ignore-group` is no argument of the editor's. Two steps, one per package.~~ One invocation after all: `cargo bench -p` resolves features for that package alone, which differ from the Build step's `--workspace` build, so each bench rebuilt dozens of crates. Both benches run from one `cargo bench --workspace --bench benchmark` with the same arguments, and the editor bench accepts the tests' `--ignore-group` and ignores it.

**A lane's poll returns what it ran (`PollOutcome::ran: Vec<RanEntry>`), vs a count and a separate timing hook.** The frame times split the UI thread's task slices by kind. Each entry the poll runs comes back with its task's kind and its wall-clock time, replacing the count it had: the count is the vector's length, so the two can't disagree. Wall clock, not the scheduler's clock: a test's fake clock never moves during a slice.

**A frame ends when the next begins, vs an explicit end.** The host calls `before_frame`, `ui`, `after_frame` and `paint`, but a frame may paint nothing (a hidden window, a test that never paints). `begin_frame` closes the frame before, so nothing depends on which phase came last.

**A freeze is measured on our work, vs the gap between frames.** A system sleep, a minimized window or vsync stretch the interval without anything of ours being slow. The work is the sum of the phases. The threshold is ten times higher in a debug build, which runs about ten times slower; otherwise every debug test running a large paste would fail on a freeze it reports. The error carries a `UiFroze` attachment: the bench's large graph, built by pastes, takes those as expected and fails on any other error.

**The slow-preview status names its node through "Show me where", vs a click that turns on the badges.** The status surface already locates an error on nodes; the status says where to turn on Show performance in its fix. A click turning the badges on would be a new kind of status action. A pure detector (`SlowPreviewDetector`) holds the hysteresis, the warm-up after a compile and the "still preview" exclusion, so they are unit-tested without an editor.

**Allocations counted on the UI thread, vs the whole process.** A frame's allocations are what its code allocates; the compile and file workers allocate whenever they run, which would make the count noise. The heap peak stays the whole process's.

**The culling test checks 256 nodes, not 1024.** A paste projects the whole document again after each node it adds (`Edit::apply`), so pasting 512 nodes took 10 s in a debug build, which the freeze detection rightly reports. 256 off-screen nodes still tell culling from drawing; the quadratic paste is for the profiling pass (`Benchmarking.md`).
