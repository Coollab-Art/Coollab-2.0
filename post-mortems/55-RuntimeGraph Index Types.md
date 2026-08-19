# RuntimeGraph Index Types

*2026 April 2*

*Superseded by [85-IrGraph and OpList.md](85-IrGraph%20and%20OpList.md) - describes the old RuntimeGraph/RuntimeGraphDesc index model, replaced by the IrGraph -> OpSequence pipeline.*

It was annoying to have to map IDs to petgraph's indices. We now use indices everywhere, so there is no need for a conversion anymore.

## Alternatives Considered

### Index type for RuntimeNodeIndex

| Option                          | Pros                                                | Cons                                                                                                            | Verdict  |
| ------------------------------- | --------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- | -------- |
| **Plain `usize`** (chosen)      | No dependency on petgraph in `runtime_desc`, simple | Requires `NodeIndex::new(index.0)` conversion in `runtime_graph.rs`                                             | Chosen   |
| **Wrap `petgraph::NodeIndex`**  | Zero conversion, direct use in graph ops            | Adds petgraph dependency to `runtime_desc` (a descriptor-layer crate that should be GPU/graph-library agnostic) | Rejected |
| **UUID** (was the old approach) | Globally unique, good for cross-graph references    | Overkill, requires HashMap indirection, heavier hashing                                                         | Removed  |

### Why not ditch petgraph?

We considered replacing petgraph with a custom `HashMap<RuntimeNodeIndex, Node>` + adjacency list. Our graphs are small (10-50 nodes), so performance is irrelevant. But petgraph gives us battle-tested toposort and cycle detection for free, so we keep it. The conversion between our `RuntimeNodeIndex(usize)` and petgraph's `NodeIndex` is trivial and confined to `runtime_graph.rs`.

## Invariant

**Nodes in `RuntimeGraph` must be added in the same order as in `RuntimeGraphDesc`**, so that `RuntimeNodeIndex(n)` corresponds to `petgraph::NodeIndex::new(n)`. This is enforced by the construction loop in `RuntimeGraph::new()`.