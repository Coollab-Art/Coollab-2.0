One redesign of how the [[Runtime]] instantiates, executes, caches and holds state. Steps 1 to 5 landed, each with its post-mortem: a shared runtime and caller-owned simulations (`216-Shared Runtime and Simulation.md`), instantiation off the UI thread (`217`), keys and pull execution (`218`), one cache store (`219`), a measured memory budget (`220`), images as handles (`221`), a flat module of called functions (`222`), step and render (`223`), scenes as called functions (`224`), in-place writes (`225`), compute passes on pins (`226`), one state node (`227`). What is still open:

- Async ops (step 6), already decided in `192-Task System.md` ("Async per package"): does waiting live in `step` only, so a render never waits?
- Fixed-timestep simulation, several updates per render ([[Fluid Simulation]], physics): a per-scene update rate comes with [[Pin Semantic]].
- Who picks a state's resolution: the largest live output, or a setting of the graph? A state is pulled at the size its step runs at.
- State carried over a recompile, call sites and state ids from authored node ids (step 7).
- In-place state updates: an optimization pass over the general in-place rule - reordering a state's readers before its update, a ring handing its previous value over during a step (`225-Ownership and In-Place Writes.md`).
