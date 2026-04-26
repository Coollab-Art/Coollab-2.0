# Switcher Node

*2026-04-02*

The Switcher is a RuntimeNode for VJing that holds multiple subgraphs (scenes) and renders the active one, selected via a Blackboard variable (controllable from UI, OSC, HTTP).

## Alternatives Considered

### How should the Switcher relate to the parent RuntimeGraph?

| Option                                              | Pros                                                                                                                | Cons                                                                                               | Verdict  |
| --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | -------- |
| **Self-contained RuntimeNode** (chosen)             | Simple, no parent graph mutation, subgraphs share parent's wgpu/encoder/pools via ExecutionContext, clean isolation | Parent graph can't "see" individual scene nodes                                                    | Chosen   |
| **Graph mutation at runtime** (design doc proposal) | Scene nodes visible to parent, topo sort handles everything                                                         | Complex: requires dynamic node add/remove, recomputing topo sort, format conversions become harder | Rejected |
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

Wrap with modulo (like Python array indices), not clamp. Default to 0 if variable missing or wrong type. Empty switcher returns 1x1 transparent black image.

### UI placement?

The Switcher is a special wide node inside the existing node graph canvas (not a separate view). This allows connecting nodes to the Switcher's output later.

## Naming Convention

"Scene" is a UI/editor concept. "Subgraph" is the Runtime concept. The editor maps scenes to subgraphs. At the desc/runtime layer, the field is `subgraphs: Vec<RuntimeGraphDesc>`. At the editor layer, the field is `scenes: Vec<SceneState>`.

## Variable Sharing Across Subgraphs

If two scenes define the same variable name (e.g. `/Exposed/speed`), they share the variable in the Blackboard. This is intentional and desirable (both react to the same control). No prefixing needed for now (e.g. scenes/<scene_name>/my_var).

## Version / Caching Strategy

For now, `RtnSwitcher::version()` returns `NodeVersion::AlwaysChanges` — the active subgraph is re-rendered every frame. This avoids the complexity of tracking version changes across subgraph boundaries.

## NodesMenu Refactoring

The `NodesMenu` component was refactored to take an `on_node_selected: EventHandler<CompiledNode>` callback instead of directly setting the runtime graph. The compilation logic was extracted into `compile_node()`. The standalone NodesMenu in the right panel was removed; it now only appears inside the Switcher's "+" popup.

## Notes for Later

- **Version optimization**: Hash `active_subgraph_index + active scene's output version` instead of `AlwaysChanges`
- **Transitions**: Currently cut-only. Transition effects (hardware blending or shader-based) need a transition subgraph that takes two Images and a Percentage
- **Thumbnails**: Scene cards should show a preview thumbnail (render at small resolution)
- **Scene removal UI**: `remove_scene()` is implemented but no UI button yet
- **Nested switchers**: Works naturally since `RuntimeGraphDesc` can contain a Switcher node
- **Preload**: Implemented — see `62-Lock Contention and Image Preloading.md`. `RtnLoadImage` caches images and `preload()` is called at graph creation. GPU pipelines are also created at graph creation time (in `RtnRenderPass::new()`)
- **Layers**: Scenes should stack via layers (columns in the Resolume sense). Each layer is a Switcher row
- **Scene-local time**: Each scene may want its own local time that restarts on switch. See `Time.md` in Obsidian
- **Snapshot Tests**: should evolve to allow to test not only ISFs, but any project / runtime graph, to allow testing the Switcher feature
- **Graph outputs are not settled**: Currently `output_node_id` lives inside `RuntimeGraphDesc` and `execute_graph()` returns `Option<RuntimeData>`. But graphs could have 0 outputs (side-effect graphs, e.g. Lua updating Blackboard variables), 1 output (current case), or multiple outputs (e.g. a graph producing both an image and a depth buffer, or feeding multiple output windows). This points toward decoupling outputs from the graph: `output_node_id` should probably live outside `RuntimeGraphDesc`, with the caller specifying which node(s) to read from after execution. The graph itself is just a DAG of nodes that gets executed; what you do with the results is a separate concern