# RuntimeGraph Execution

*2026-02-25*

## What We Built

Replaced the old recursive, lock-based `RuntimeContextHandle` with a DAG-based, single-threaded execution model:

- **petgraph `DiGraph`** stores `Box<dyn RuntimeNode>` as node weights
- **Topological sort** (`petgraph::algo::toposort`) computes a linear execution order at graph creation time
- **`ExecutionContext`** replaces `RuntimeContextHandle` — plain references, no locks, no Arc
- **`NodeKind` enum** (`Cpu`/`Gpu`) classifies each node for command encoder batching
- **Command encoder batching**: consecutive GPU nodes share a single `wgpu::CommandEncoder`, flushed only when a CPU node depends on GPU results or at end of frame
- **Output cache**: `HashMap<NodeIndex, RuntimeData>` stores each node's output as it executes; downstream nodes look up the cache instead of recursively executing upstream

## Alternatives Considered

### 1. Threading Model

| Option                                   | Pros                                                                                           | Cons                                                                                                                                                                                                                                 | Verdict                                                                                                                                                |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Single-threaded render loop** (chosen) | No locks, no deadlocks, simple to reason about, GPU render work cannot be parallelized anyways | Can't parallelize CPU-heavy nodes                                                                                                                                                                                                    | Chosen — the GPU is inherently sequential, and CPU parallelism can be added later without changing the architecture                                    |
| **Tokio tasks per node**                 | Independent update schedules, natural for async work                                           | Requires Arc+Mutex everywhere, caused deadlocks in practice, adds complexity for no GPU gain. Instead some nodes with fixed update schedules will just have an internal timer to know if they need to update or not on a given frame | Rejected                                                                                                                                               |
| **Thread pool for CPU nodes**            | Could parallelize expensive CPU work                                                           | Premature — no CPU nodes yet, adds complexity                                                                                                                                                                                        | Deferred — the single-threaded loop doesn't paint us in a corner, CPU parallelism can be added later by spawning tasks for CPU nodes and awaiting them |

### 2. Execution Model (Push vs Pull)

| Option                          | Pros                                                                           | Cons                                                                                                                     | Verdict                                                                                                                 |
| ------------------------------- | ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------- |
| **Pull (recursive)**            | Only computes what's needed                                                    | Deep call stacks, hard to share command encoders, borrow conflicts when bind group creation triggers recursive execution | Was the old approach, caused problems                                                                                   |
| **Push (topological)** (chosen) | Flat execution loop, easy encoder batching, natural cache, no borrow conflicts | Computes all nodes even if output doesn't need them                                                                      | Chosen — but we will have to be careful to remove unused nodes from the graph so they don't get computed unnecessarily. |


### 3. State Management

| Option                                                 | Pros                                          | Cons                                                                  | Verdict                                                 |
| ------------------------------------------------------ | --------------------------------------------- | --------------------------------------------------------------------- | ------------------------------------------------------- |
| **`RuntimeContextHandle` (shared state with RwLocks)** | Conceptually simple sharing                   | Deadlocks in practice, verbose `.lock()` chains, hard to reason about | Was the old approach, removed                           |
| **`ExecutionContext` with plain references** (chosen)  | Zero-cost, no locks, compiler-enforced safety | Fields on `Runtime` must be borrowed carefully                        | Chosen                                                  |
| **ECS / Bevy-style**                                   | Powerful scheduling, change detection         | Massive dependency, overkill for current needs                        | Rejected — can reconsider if we need complex scheduling |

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

## Notes for Later

### Should Implement Soon
- **Bind group caching**: Don't recreate bind groups + layouts every frame when inputs haven't changed (`bind_group.rs` TODOs)
- **Node output caching across frames**: Currently `node_outputs` is destroyed every frame. With version numbers on nodes, we could skip re-executing nodes whose inputs haven't changed.
- **`id_to_index` map**: The `HashMap<RuntimeNodeId, NodeIndex>` indirection in RuntimeGraph is inelegant. Consider if petgraph supports custom ID types.

### Format Negotiation and Conversions

This is a big upcoming topic. The core question: **who handles format conversions between nodes — the Compiler or the Runtime?**

#### The Problem

A node might produce data in various formats. For example:
- A shader node naturally outputs a GPU texture, but a downstream CPU node needs a CPU image
- A node outputs in sRGB, but the next node expects LinearRGB
- Some nodes don't care about their input format at all (e.g. a node that swaps red and green channels works the same in sRGB or LinearRGB, and doesn't care if alpha is straight or premultiplied)
- A node's output might be consumed by multiple downstream nodes, each needing a different format

#### Approach 1: Compiler-side conversions

The Compiler analyzes the graph, determines where format mismatches occur, and injects explicit conversion nodes (e.g. "Convert sRGB -> LinearRGB") into the RuntimeGraphDesc. Runtime nodes can then assume their inputs are always in the expected format, without checking or converting.

**Pros**: Clean separation, runtime stays simple, conversions are visible in the graph, can optimize globally (e.g. avoid redundant conversions by choosing the right format at the source).

**Cons**: Harder to handle when the runtime graph changes dynamically (Switcher node). The Compiler would need to re-plan conversions whenever the Switcher changes scenes. Also, the Compiler might force suboptimal format choices: e.g. a Switcher node would have to always output the same format (say GPU texture), even if some of the scenes it instantiates naturally produce CPU data and the consumer actually wanted CPU — causing unnecessary CPU->GPU->CPU round-trips.

#### Approach 2: Runtime-side conversions

Nodes check what format they received and convert lazily at execution time. The Runtime handles all format mismatches transparently.

**Pros**: Simple to implement, naturally handles dynamic graph changes (Switcher), no need for the Compiler to know about formats.

**Cons**: Might be slightly less performant because we need to check at runtime if we need to convert or not (probably negligible). Makes the Runtime a bit more complex (not too bad though, and probably adds less complexity that it would add in the Runtime)

#### Producer-Side Format Selection

A node might be able to produce data in various formats natively. Depending on what the following node needs, we could tell the producer to already produce it in the right format, avoiding a conversion entirely. For example:
- Probably no node would naturally produce both CPU and GPU data
- But for color spaces it's likely that a node can create several types: a node could accept as input several color spaces and not care about it (e.g. a simple node that swaps red and green channels doesn't care if the input is sRGB or LinearRGB, and doesn't care if alpha is straight or premultiplied)

This ties into the negotiation mechanism: query the producer for what it can output, the consumer for what it can accept, and pick the best common format.

#### Current Thinking

The Compiler approach has a real problem with the Switcher node: it forces the Switcher to always output the same kind of data (either GPU or CPU), when actually some scenes will output CPU and others GPU. If the receiving node wanted CPU, in some cases we'd do unnecessary CPU->GPU->CPU conversions. Runtime-side conversions handle this naturally.

That said, runtime-side conversions won't cost much performance (especially with the multi-format cache), and add less complexity in the Runtime than the equivalent logic would add in the Compiler. So actually doing conversions at runtime might not be a bad idea — unless we find a nice way to do this in the Compiler without performance problems.

#### Format Negotiation Between Producer and Consumer

Some nodes can produce or consume several formats. Instead of always converting, we should **negotiate** the optimal format:
- Query the producer: "what formats can you output?"
- Query the consumer: "what formats can you accept?"
- Pick the best common format (avoiding a conversion entirely if possible)
- If no common format exists, insert the cheapest conversion

This is especially relevant for color spaces: many nodes are format-agnostic and should just pass through whatever format they receive.

#### RuntimeData Multi-Format Cache

A node's output (`RuntimeData`) should be able to cache multiple formats simultaneously. A single output might be consumed in several different formats: for example, a node produces a GPU texture, but downstream we need it both as a GPU texture and as a CPU image, and maybe we need the CPU image (or GPU texture) in two places but with two different color spaces. So a RuntimeData should cache all of the formats that have already been computed/converted.

This avoids redundant conversions when the same output is consumed in different formats by different downstream nodes.

### Switcher Node (VJing / Scene Switching)

One of the next big features is a **Switcher** for VJing, similar to Resolume, where you can change the current scene that is playing.

Parts of the RuntimeGraph might not need to be executed when the corresponding scene is not active. But we still want to **create all GPU/Runtime objects (shaders, etc.) for all possible scenes** to avoid lag at runtime when switching between scenes.

This is potentially a problem with always executing all nodes in topo order. The approach: the Switcher would be a RuntimeNode that actually **modifies the RuntimeGraph at runtime** — removing inactive scene nodes from the graph (while keeping the corresponding GPU objects alive), and re-adding them when that scene becomes active again. This way the topo-sorted execution loop naturally skips inactive scenes without needing conditional execution logic.

This has implications for format conversions (see above): the Switcher dynamically changes the graph, which makes Compiler-planned conversions harder to get right.

### Other Future Architecture
- **Different render sizes per output**: Currently all nodes share `render_size` from the preview rect. But the various outputs could have different render sizes, in which case we need to execute each subpart of the graph corresponding to each output with a different render size. Options:
  - Execute subgraphs per-output with different render sizes
  - One independent RuntimeGraph per output — but then they can't share anything, like some CPU buffer that doesn't depend on the render size. And also if two outputs have the same render size and share some intermediate render steps, it would be lots of wasted effort to recompute the same intermediate image twice (e.g. one screen shows an image, and the second screen shows the same image but blurred)
  - Need to think about this when multi-output becomes concrete.
- **CPU parallelism**: The topo-sorted loop can be extended to spawn tasks for independent CPU nodes (nodes with no dependency between them in the same "level" of the DAG).
- **Independent update schedules**: Some nodes (Game of Life, video playback) should update on their own schedule, not just at 60fps. Timer-based triggers inside the node (not Tokio tasks — we chose single-threaded).
- **RuntimeData multi-format cache**: See above.