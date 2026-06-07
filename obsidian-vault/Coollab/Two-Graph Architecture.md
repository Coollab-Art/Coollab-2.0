Future direction for the [[Runtime]] graph: two distinct representations, each with one clear job. Not built yet - parked here as the "Plan 2" follow-up to the variable-driven-parameters work (shipped in `83-Node Parameters as Variables.md`).

- **Authoring / intent graph** - what the compiler first generates, and what we view/edit in the rtgraph debug view. Everything explicit: constants, variable reads, and render size are all producer nodes; every parameter is a pin that can be plugged into any node. "Here are all the low-level things that need to happen, here is my intent."
	- Needs a typed `NodeOutput` value-union (Image | Size | Float | Enum | String | Path | ...) so pins are type-checked.
- **Optimized execution form** - a lowering / constant-folding pass turns the authoring graph into the most optimal sequence of operations.
	- Inline constants (constant-folding), drop runtime polymorphism where types are statically known (specialized nodes), and likely bake the topo-sort into a register-machine-style sequence (like at Spiders: nodes write registers, later ops read them) rather than a graph.

- Driver / justification: the [[Coollab Player]] standalone export and the [[Perform Mode]] (hardcode everything except the user's chosen "exposed" Variables = constant-folding) and any measured perf need.

How the shipped Plan 1 pieces feed in:
- `Source<T> = Constant(T) | Variable(VariableId)` might be forward-compatible: it might be the folded param form the optimized graph wants (inlined literals + live exposed-variable reads). Add a `Node(RuntimeNodeIndex)` variant for genuine wires.
- `UniformSourceDesc` (its `BlackboardVariable | RuntimeNode | RenderSize` enum) folds into the same generic pin/`Source` paradigm.
- Render size is a producer-node / pin (an ambient `render()` input), NOT a [[Blackboard]] variable - see [[Variable]]. Today the resize node reads `ctx.render_size` via `ResizeTarget::RenderSize`; in this model it'd be a RenderSize node feeding a pin.

- Open: do constants literally become nodes in the authoring graph, or stay inline there too and only the *pins* generalize? The "everything is a node" purity is nice for the editor UI but the optimizer is what makes it affordable to execute, so the authoring graph can't ship without the optimizer.
