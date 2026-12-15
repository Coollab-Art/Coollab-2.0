# Switcher Node

*2026 April 2*

*Superseded by [105-Graph as Node and Ir Wrapper.md](105-Graph%20as%20Node%20and%20Ir%20Wrapper.md) - describes the Switcher as a RuntimeNode holding RuntimeGraphDesc subgraphs, an architecture replaced by the IrGraph -> OpSequence pipeline.*

The Switcher is a RuntimeNode for VJing that holds multiple subgraphs (scenes) and renders the active one, selected via a Blackboard variable (controllable from UI, OSC, HTTP).

## Alternatives Considered

### How should the Switcher relate to the parent RuntimeGraph?

| Option                                              | Pros                                                                                                                | Cons                                                                                               | Verdict  |
| --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | -------- |
| **Self-contained RuntimeNode** (chosen)             | Simple, no parent graph mutation, subgraphs share parent's wgpu/encoder/pools via ExecutionContext, clean isolation | Parent graph can't "see" individual scene nodes                                                    | Chosen   |
| **Graph mutation at runtime** (earlier post-mortem proposal) | Scene nodes visible to parent, topo sort handles everything                                                         | Complex: requires dynamic node add/remove, recomputing topo sort, format conversions become harder | Rejected |
| **Flat graph with skip flags**                      | Simple execution model, all nodes always in graph                                                                   | Bloats the parent graph, all scenes' nodes always present even if inactive                         | Rejected |

### Per-subgraph caches vs shared top-level caches?

| Option                                                     | Pros                                                                                                                           | Cons                                                                                                                                              | Verdict  |
| ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------- | -------- |
| **Per-subgraph `node_caches` + `resource_store`** (chosen) | Avoids NodeIndex collisions between independent petgraphs, clean isolation when switching scenes, old scene's cache stays warm | More memory (inactive scene caches stay alive)                                                                                                    | Chosen   |
| **Shared top-level caches with composite keys**            | Less memory, simpler architecture                                                                                              | NodeIndex collision (different RuntimeGraphs use independent petgraph indices), needs `(scene_index, NodeIndex)` keys, stale data on scene switch | Rejected |

The NodeIndex collision problem was the dealbreaker for shared caches.

### Scene selection variable type?

| Option                    | Pros                                                         | Cons                                                                                      | Verdict  |
| ------------------------- | ------------------------------------------------------------ | ----------------------------------------------------------------------------------------- | -------- |
| **Int variable** (chosen) | Simple, trivial to control via OSC, no extra accessor needed | No scene names visible in variable                                                        | Chosen   |
| **Enum variable**         | Scene names visible as enum values, nicer for discovery      | Requires adding `index()` accessor to EnumData, more complex to update when scenes change | Rejected |

### Where should scene names live?

| Option                   | Verdict                                                                                                                                                  |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Editor-only** (chosen) | The Runtime doesn't need scene names. The desc just has a `Vec<RuntimeGraphDesc>` indexed by position. Names live in `SwitcherSceneState` in the editor. |
| **In desc too**          | Small overhead for debug labeling, but unnecessary coupling.                                                                                             |

### Where should `output_node_id` live?

Moved `output_node_id` from `Runtime` struct into `RuntimeGraphDesc` (and correspondingly into `RuntimeGraph`). Nice for the Switcher because each subgraph needs its own output node, and the Switcher reads it from the subgraph's `RuntimeGraph`. Having it in the Runtime is not necessary since we don't reuse a graph between outputs with different main node IDs.

### Invalid subgraph index behavior?

~~Wrap with modulo (like Python array indices), not clamp. Default to 0 if variable missing or wrong type. Empty switcher returns 1x1 transparent black image.~~ A selection naming an empty cell now does nothing, and None fades its layer out (`371-Switcher Scene.md`).

### UI placement?

~~The Switcher is a special wide node inside the existing node graph canvas (not a separate view). This allows connecting nodes to the Switcher's output later.~~ The Switcher is now a kind of scene, edited as a grid of its own (`371-Switcher Scene.md`).

## Naming Convention

"Scene" is a UI/editor concept. "Subgraph" is the Runtime concept. The editor maps scenes to subgraphs. At the desc/runtime layer, the field is `subgraphs: Vec<RuntimeGraphDesc>`. At the editor layer, the field is `scenes: Vec<SceneState>`.

## Variable Sharing Across Subgraphs

If two scenes define the same variable name (e.g. `/Exposed/speed`), they share the variable in the Blackboard. This is intentional and desirable (both react to the same control).

## Version / Caching Strategy

`RtnSwitcher::version()` returns `NodeVersion::AlwaysChanges` - the active subgraph is re-rendered every frame. Avoids the complexity of tracking version changes across subgraph boundaries.

