Reading of Field, the kernel language of [[Infinite]] (an open-source node-based audiovisual workstation, `github.com/n1m21n/Infinite`, its README, `Field_Language_Manual.pdf` for Field 2.0, and its `.claude/skills/field-compiler` and `field-domains` design notes, which still hold open questions; the source was not read). A design reference for step 3's scene-file conventions (`x()`, `x_at(p)`) and step 4's computed properties of the functions plan ([[ValueFunction]]), not a toolchain candidate.

## What Field is

- A kernel is a short body run once per element of a domain (element, pixel, sample, frame). It reads the current element through reserved bare names (`P N Cd i count t`, `uv col res`), never an explicit read call.
- Inputs: `input pixel image name` (one texture, a second refused), `input sample audio sidechain`. Parameters: `param float speed = 2.0 [0.1, 10.0]`, a modulatable knob, float only. State: `attrib` per-element scratch, `state` reads last frame's value, survives hot reload, saved with the patch (a ping-pong texture in a pixel kernel).
- Reads elsewhere: only on state cells, `A(uv + d)`, with the boundary declared on the cell (`[wrap]`, `[border]`, clamp by default); neighbour reads `X.at(k)` always see the input, never this pass's writes, so the result does not depend on element order.
- The domain is mostly chosen by the host node type (Field Pixel, Field Modifier...); within it, a lattice join `graph ⊑ frame ⊑ {element | pixel | sample}` seeded by the reserved names gives each expression its rate, and whatever is coarser than the kernel's domain is hoisted out of the loop (`sin(t)` once per frame) - "the entire performance payoff". Element, pixel and sample are incomparable: an explicit `reduce.*`, `resample` or `downsample` moves between them; broadcasting coarse to fine is implicit.
- Errors name both operands' domains, both spans, and the transfer operator that would fix it ("a bare 'type error' here is useless, because the user never wrote a domain anywhere"). A broken program keeps playing its last good one, not recompiled each frame.
- Every Field node is its own pass, no inlining across nodes; two domains never share a body (a reduce leaves its node and re-enters another as a `param`). `if()` in pixel kernels lowers to `mix()`. Declared output pins carry a fixed 0 today.

## Worth taking

- Its error format - both spans, both rates, the operator that fixes it - for our located reasons (step 4's "needs the fragment stage", step 5's "GPU-only").
- "Constant in its parameter" as a **rate**, not a flag: hoisted out of the per-point code to a uniform or the CPU, the lattice join being the same dataflow our reflection over naga IR does. Ask at step 5 whether the constant property should become a rate (per graph / per frame / per point).
- The boundary mode declared once on the input (clamp, wrap, border), beside the bounds of an input read elsewhere (`x_at`)?
- Reads elsewhere see the input, never this pass's writes - order-independent, which `x_at` gives by construction (ValueFunctions are pure).
- Pure, seeded random functions (`rand(min, max, speed, seed)`), no hidden RNG state - for the shipped `random` module.
- A failed compile keeps the last good program and is not retried each frame - already in the plan's hot reload.

## Rejected

- The domain chosen by the node type plus magic reserved names, with per-domain dialects => NO, our properties are computed by reflection over the IR, and a scene file is one dialect.
- Incomparable domains split into separate nodes joined through params => NO, our pins carry the type; lifting, map and reduce stay typed dataflow.
- Declared outputs that silently carry 0 => NO, a pin that exists must work.
- `param` float-only, `if` as `mix` => NO, artificial limits WGSL doesn't have.
- Reads elsewhere only on state => NO, any input declared "read elsewhere" may be, the bake behind it decided by the representation pass.
- Nothing in Field matches our `expect: [...]` assertions, `gradient_of_<id>` helpers or the fragment-stage / GPU-only properties: its only inferred facts are a node's domain and each value's rate. Nothing here bears on the composer decision of step 2.
