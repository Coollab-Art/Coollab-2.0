A semantic, or role, per pin: what a pin means beyond its data type ([[Time]], [[Render Size]], a transition's progress, an effect's primary image), from which a node's role is derived rather than stored. Not designed yet; this note gathers what the rest of the vault and the post-mortems expect of it. The densest earlier material is the "New runtime data model, pin semantic etc" section of `Roadmap Dev.md` and the pin semantic item of [[Editor]].

## What exists instead today

- Roles are recovered by name convention: `inputImage` means post-process in the scene library, `startImage`/`endImage`/`progress` a transition (`106-Compile Functions Return IrNode.md`, which chose the convention over a half-built semantic system serving only the linker).
- `compiler`'s `signature.rs` has a `TODO(PinSemantic)` for the signature type the semantics define; `coollab-scenes` leaves the kinds of scenes (generators, modifiers, transitions) to them.

## What waits for it

- Its taxonomy: the semantic set, how it meets data types, the editor auto-wiring and validating by it; ambient (auto-filled) pins against role pins, and whether semantics live on the `DataGraph` only or the `IrGraph` too ([[Editor]]).
- A scene's interface - computed, never stored - and scene kinds beyond graphs: layers, timelines, switcher cards that are graph scenes ([[Scene]], `211-Scenes and Library Copies.md`).
- The [[Image Switcher (Launchpad Node)]] back in the editor and the library (`224-Scenes as Called Functions.md`): its selection and its per-scene clocks become arguments of its calls, which removes the state it keeps of its own (`HACK(Switcher)`, `222-Flat Module.md`). Its "+" menu ([[Editor]]), whether `DtnSwitcher` splits into a data-level node and an atomic ([[Compiler]]), and the scene calls it puts in gated bodies (`231-Callees Compiled by the Compiler.md`) come with it. It is the first node needing structural state authored, which should not become a second `AuthoredNode` variant ([[Node Identity]]).
- Time, FrameIndex and the other roles as arguments of the calls they reach ([[Variable]] redesign, done together): whether a render takes the variables its step ran with, or none (`223-Step and Render.md`, [[Runtime]]); variables carried over a recompile, so an animated shader does not jump back at each keystroke ([[Live Coding]], `229-State Across Recompiles.md`); Date, [[Frame Index]] and [[Render Size]] as source nodes, or not nodes at all ([[Editor]]).
- What a `Source` is, and the key system finished without special cases: a state read as a `State` source, audio as a `Stepped` one, the switcher's state gone ([[Runtime]]).
- A per-scene update rate: fixed-timestep simulation, several updates per render ([[Fluid Simulation]], [[Runtime]]).

## What the runtime guarantees it (`243-Planned Calls.md`)

- A call's state survives frames nothing pulls it: nothing prunes the states, the op memory or the switchers' states; only the memory of a call no step pulled goes, a cache. Histories are indexed by the simulation's step count, so a hidden scene's past still ages: a depth-2 read on its return sees `[last, last]`. Left to this redesign.
- A role parameter is keyed by its resolved value, and a callee that does not read an argument does not move its caller: a still image stays cached while time runs.
- Stepping a call without pulling its output fits the planned calls (a planned call saying what is asked of it, a reachability from the sinks alone), not built. A call stepped N times a frame is one child pull per tick, decided as it is made, its caller keyed by its tick index; histories then count the call's own ticks, carried over with them.
- A query is an ordinary call feeding a plan input, computed before what depends on it, cached by what it reads, and published.
- `Operand::Stored(key)` should be keyed by its value's hash, as a variable is today, not by a version local to one simulation's value store: the preview and an export would otherwise hold one key for two values, or lose the sharing between simulations.
