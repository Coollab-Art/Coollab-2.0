How a seed varies per instance, and the instance roles a copy reads: notes from the slots plan's debate (its section G), deferred to the [[Particle]] work and any other instancing (Duplicate, mosaics, instancing on a grid). Today `seed` is a local role on an `Integer` slot, an authored constant like any other value, folded when narrowed to 32 bits; a particle scene's placement already draws its own numbers (`280-Particle Random Draws.md`).

## Seed model (agreed in debate as a direction)

- A seed is a constant chosen by its author: a scene's look stays the same wherever it is placed unless someone opens its variation deliberately
- A "vary" checkbox on any seed slot, off by default: mix my own constant with my enclosing scene's `seed` input. A scene exposes one `seed` input only if at least one seed inside opted in
- Placed in a parent, that `seed` input is fixed by default, and the parent's author decides whether it stays fixed or varies too (exposing the parent's own `seed`). Variation travels up exactly as far as each author lets it; nothing forwards automatically
- A neutral value: the scene's `seed` input at 0 means "no variation", the effective seed being the UiNode's own constant; any other value gives a stable `hash(constant, scene seed)`. So opting in never changes a look until someone varies it, and with instance numbering from 0 the first instance shows the authored look
- Two opted-in UiNodes stay uncorrelated, each mixing in its own constant
- An instancing container fills the instanced scene's `seed` input per copy; how it derives those values (its copy numbers, particle ids) is its own business, decoupled from the instance roles below
- => NO, seed as an inherited role forwarded like the time: every noise UiNode in a scene would get the same seed and look identical. A seed is local, and sharing one across a scene is an explicit wire from a Seed input ([[Pin Semantic]])
- The .mod protocol fills `seed` from the host ("stable per instance"); in Coollab it is an authored constant, varied only through the model above

## Instance roles (ideas)

- `instance_id`: which copy this is, as a stable id (a particle's id survives births and deaths, where an index would shift). Inherited, since every UiNode in a copy shares it; nested containers combine theirs with the one they inherit; 0 at the root. Read explicitly through an Instance ID UiNode, for non-random per-copy variation (colour, offset, delay). A per-row iteration's `instance_id` is the row's `element_id` ([[Tables]])
- `instance_index`, where an index makes sense (a Duplicate of N copies, a mosaic, instancing on a grid), giving more control than an id:
	- in 1D, 2D (a mosaic cell) or 3D (instancing on a 3D grid)
	- with the total count per axis ("the 2nd out of 14"), which may be infinite
	- as a progress, a normalized number in [0, 1] per axis, often more useful than index plus count; it doesn't exist when the count is infinite

## Ideas to judge when testing

- Same-seed hint: same-type UiNodes in a scene with the same seed constant render the same pattern, mostly from duplicating or copy-pasting a UiNode. An editor hint with "re-roll this one's seed" and "share through an input UiNode" (which makes intended sharing explicit and editable in one place). Alternative: pasting a UiNode re-rolls its seed automatically
- Identical copies: an instancing container whose scene exposes no `seed` could show "every copy looks the same", with a one-click "let this scene vary per instance" ticking "vary" on every seed inside, down the levels. Interesting, but unsure it is worth it

## Open

- Seeds randomized once at UiNode creation (two noise UiNodes added in a row look different), or a fixed default like 0 (tutorials and screenshots match)?
- Whether `instance_index` and `instance_id` are both inherited, and what nested containers do with indexes: an inner index shadowing the outer one, or both available?
- One `seed` input per scene, or several named ones (varying some seeds per particle and others per mosaic row)?
