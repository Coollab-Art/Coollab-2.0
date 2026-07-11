# RuntimeGraph Execution

*2026 February 25*

*Superseded by [85-IrGraph and OpList.md](85-IrGraph%20and%20OpList.md) - describes the old RuntimeGraph architecture, replaced by the IrGraph -> OpSequence pipeline.*

## Context

The old recursive, lock-based `RuntimeContextHandle` caused deadlocks and borrow conflicts (bind group creation triggered recursive execution). We needed a model that the borrow checker can follow and that lets command encoders be shared cheaply across GPU nodes.

## Alternatives Considered

### 1. Threading Model

| Option                                   | Pros                                                                                           | Cons                                                                                                                                                                                                                                 | Verdict                                                                                                                                                |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Single-threaded render loop** (chosen) | No locks, no deadlocks, simple to reason about, GPU render work cannot be parallelized anyways | Can't parallelize CPU-heavy nodes                                                                                                                                                                                                    | Chosen - the GPU is inherently sequential, and CPU parallelism can be added later without changing the architecture                                    |
| **Tokio tasks per node**                 | Independent update schedules, natural for async work                                           | Requires Arc+Mutex everywhere, caused deadlocks in practice, adds complexity for no GPU gain. Instead some nodes with fixed update schedules will just have an internal timer to know if they need to update or not on a given frame | Rejected                                                                                                                                               |
| **Thread pool for CPU nodes**            | Could parallelize expensive CPU work                                                           | Premature - no CPU nodes yet, adds complexity                                                                                                                                                                                        | Deferred - the single-threaded loop doesn't paint us in a corner, CPU parallelism can be added later by spawning tasks for CPU nodes and awaiting them |

### 2. Execution Model (Push vs Pull)

| Option                          | Pros                                                                           | Cons                                                                                                                     | Verdict                                                                                                                 |
| ------------------------------- | ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------- |
| **Pull (recursive)**            | Only computes what's needed                                                    | Deep call stacks, hard to share command encoders, borrow conflicts when bind group creation triggers recursive execution | Was the old approach, caused problems                                                                                   |
| **Push (topological)** (chosen) | Flat execution loop, easy encoder batching, natural cache, no borrow conflicts | Computes all nodes even if output doesn't need them                                                                      | Chosen - but we will have to be careful to remove unused nodes from the graph so they don't get computed unnecessarily. |


### 3. State Management

| Option                                                 | Pros                                          | Cons                                                                  | Verdict                                                 |
| ------------------------------------------------------ | --------------------------------------------- | --------------------------------------------------------------------- | ------------------------------------------------------- |
| **`RuntimeContextHandle` (shared state with RwLocks)** | Conceptually simple sharing                   | Deadlocks in practice, verbose `.lock()` chains, hard to reason about | Was the old approach, removed                           |
| **`ExecutionContext` with plain references** (chosen)  | Zero-cost, no locks, compiler-enforced safety | Fields on `Runtime` must be borrowed carefully                        | Chosen                                                  |
| **ECS / Bevy-style**                                   | Powerful scheduling, change detection         | Massive dependency, overkill for current needs                        | Rejected - can reconsider if we need complex scheduling |

### 5. Command Encoder Strategy

| Option                                                              | Pros                                                          | Cons                                                      | Verdict                             |
| ------------------------------------------------------------------- | ------------------------------------------------------------- | --------------------------------------------------------- | ----------------------------------- |
| **One encoder per GPU node**                                        | Simple                                                        | Lots of queue submits, poor batching                      | Rejected                            |
| **One encoder per frame**                                           | Minimal submits                                               | Can't flush mid-frame for CPU nodes that need GPU results | Insufficient for CPU-GPU-CPU chains |
| **Shared encoder, flush on CPU-depends-on-GPU boundaries** (chosen) | Optimal batching, handles CPU-GPU-CPU chains, minimal submits | Slightly more complex flush logic                         | Chosen                              |

### 6. Graph Library

| Option                              | Pros                                                                                              | Cons                                                   | Verdict              |
| ----------------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------ | -------------------- |
| **Hand-rolled `HashMap<Id, Node>`** | No dependency                                                                                     | No topo sort, no cycle detection, manual edge tracking | Was the old approach |
| **petgraph** (chosen)               | Battle-tested topo sort, cycle detection, `DiGraph` with typed weights, already in workspace deps | Extra dependency (already existed)                     | Chosen               |

## Key Design Decisions

- **`RuntimeNodeDesc::dependencies()`** extracts dependency edges from descriptors at graph construction time, via `BindGroupDesc::collect_dependencies()`. This keeps the dependency logic in the descriptor layer.
