
Installing nodes from the marketplace will be very easy, and if you want to avoid the marketplace you can still install nodes manually by putting them in the right folder. There will even be a tutorial on how to do it. But we will not go out of our way to make it easier to install nodes outside of the marketplace.

How do we encrypt sold nodes so that users can't just re-sell them for cheaper?
At least we can upload just the generated [[IrGraph and OpList|OpSequenceDesc]], more compact, and at least we don't share the source projects, so making modifications to it is a bit harder, and the source project can also serve as a proof that your are the original author.

Design questions for [[IrGraph and OpList|OpSequenceDesc]] serialization (separate from project save/load — see [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md) for current state of the test runner's `Test` enum, which can grow a third variant when this lands):

- Which wgpu types do we serialize? `TextureFormat`/`FilterMode` are enum-like and trivial. `ShaderSource` is the hard one — do we embed the WGSL string (large, lets the runtime recompile per device) or the compiled bytes (compact, locked to a specific wgpu version)?
- Version skew handling — a v0.5 graph loaded by a v0.6 runtime. Schema migration like project save/load uses, or hard refusal? The marketplace probably needs migration so old purchases keep working.
- Format: human-editable (json5 — easier to debug, smaller surface for adversarial input) or compact (postcard / bincode — smaller download)? Maybe both at different layers (json5 inside zip).
- Encryption to prevent re-sale (the line above) interacts with all of this — if the graph is encrypted, version-migration tooling can't run on the user's machine?

On se réserve le droit d'enlever du contenu inappropriée de la marketplace (e.g. pour éviter que les gens s'en servent comme d'un stockage cloud générique, et pour éviter le porno et autres conneries) (Possiblement il faut une vérif manuelle avant ? Qui n'est pas nécessaire dans la version privée (autre incentive pour passer à celle-là))

Find a less "commercial" name for the marketplace (can be scary) ?

When searching in nodes menu, if there is no match, then show a button offering to search on the marketplace instead. (And also a "Marketplace" tab? At least we need somewhere very accessible to search the marketplace)

