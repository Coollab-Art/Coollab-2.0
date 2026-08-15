Deduplicating identical sub-chains in the [[Compiler]]'s optimize phase - same op, same inputs, same params collapse to one node. The sibling of [[Dead-Code Elimination]]: that one prunes what nothing consumes, this one merges what is computed twice.

- Nothing implements it today. The standing rule is that duplication is *not* worked around with a bespoke sharing knob on whichever node noticed it - a general pass at lowering serves every op uniformly. A "share your pipeline" pin on [[DtnAllInOneMeshPass]] was rejected on those grounds (`141-Geometry Pass Node.md`), as was a bespoke shader pool (`109-Baked Shader Source.md`).
- Where it would pay off, none of it measured (see [[Compile-Time Performance]]):
	- An N-mesh model expands N identical shader modules, bind-group layouts and render pipelines. Likely the biggest one, since each pipeline is a driver-side shader compile at instantiate time. `TODO(Compiler)` at the site in `dtn_all_in_one_mesh_pass.rs`.
	- The [[ISF]] frontend builds a per-pass vertex shader module, matching the old per-pass compilation - see [[Shader Node]].
	- Reused embedded assets, though [[Embedded Assets Library]] already avoids that one by holding handles into a content-addressed library rather than inlining bytes.
- Wants [[Operation Purity]] first: merging two chains is only sound if they are effect-free, so that classification is a prerequisite - the same one [[Dead-Code Elimination]] needs. Pairs with the constant-folding pass noted in [[Pure Node Inputs]].
- Cross-*subgraph* CSE - across compilation units, not just within one - is the more ambitious version, parked until big graphs or export force it. See [[IrGraph and OpList]].
