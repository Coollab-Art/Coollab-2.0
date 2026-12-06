 ![[Pasted image 20251106193421.png]]

Loops wrap a sub-graph which receives info on the left (index, center of cell, etc.)
![[Pasted image 20251106193811.png]]
(And output either with a "Main node" toggle (but might be confusing with the real toggle outside). Or instead they just plug to an out pin on the right edge of the subgraph)

![[Pasted image 20251106220327.png]]

![[Pasted image 20251106220541.png]]
(Or join Image and Depth into a "3D Image" struct? (But then we need to compute both all the time))

![[Pasted image 20251106220727.png]]
Blends the two images using depth information to proper handle who is on top of who

Maybe the pins are a struct that contain several functions (instead of several data). So we can only eval the ones we are interested in, but still pass multiple at once (et Image & Depth, Shape 3D & Material) ([[Multi main functions]])

Just like Color -> Color implicitly handles alpha, Shape3D -> Shape3D would implicitly handle Material, and some nodes (like Join Shape 3D) would explicitly implement the Material function.

Check out Blender's Repeat and Simulation zones

When creating a feedback "node" it would create both IN and OUT nodes for feedback group 1. If we create another feedback it will be group 2, etc. We can duplicate IN nodes to have two refs to the IN of the same group, but we cannot duplicate OUT. Each group could have it's own color to make t distinct from the others.

Also need to be able to choose the number of frames of delay of a group, and have INs for each of those frames.

![[Pasted image 20251106222335.png]]
This version is more generic, but maybe harder to manipulate / easier to misuse it? Do we need that genericity? I like the big Feedback group below

![[Pasted image 20251106221714.png]]

## Point Set

Good use case for point set: [TD Collage tutorial](https://youtu.be/jDYtJ1HyJ8U?list=PLETIOvKqXroeKFeVh6aJnnItUI_Fh5u1N)

## Still to build

- **Leaf lint**: warn when a leaf (nothing consumes it) is neither a graph output nor a side-effecting sink (`HirStateWrite`, future OSC/NDI senders) - it executes but does nothing, a graph-author bug. Blocked on [[Operation Purity]], the same classification [[Dead-Code Elimination]] and [[CSE (Common-Subexpression Elimination)]] need. Verify with unit tests: a side-effect-free dangling leaf warns, an output or a sink doesn't.
- **Editor [[Feedback]]-group UX**: the feedback-group sketch above (one IN + one OUT node per group, per-group color, N frames of delay with an IN per frame) compiles to the Sample/Record nodes - IN = Sample(group, k), OUT = Record(group). The "cannot duplicate OUT" rule matches "one writer per buffer".
- An `Operation::execute` returns its `Vec<Data>` in the order its node declares its outputs, and [[Runtime]] cannot see the compiler's outputs struct - so that one ordering stays hand-matched (a comment in `op_orbit_camera.rs`). Closing it needs an `Operation::output_count()` (or declared output types) for the executor to assert against - a new exhaustive match over every variant. Worth revisiting once several ops are multi-output; see `142-Typed Multi-Output Nodes.md`.
	- Met again in 6b: `OpBakeRegion` returns a size and a region, hand-matched to `HirBakeRegion`'s outputs.
