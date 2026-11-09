The ISF compiler's GLSL manipulation is now fully AST-based (glsl-lang, preprocessing-first): one parse -> visitor passes -> one emit, no byte-level text hacks. See `79-GLSL AST.md` for the decisions and `78-ISF Compiler Split.md` for the earlier text-based split that localised this work.

Remaining work:

- Could a [[ShaderToy]] importer reuse [[Compiler]]'s AST infrastructure? The generic external-GLSL fixes are already bundled image-agnostically (`external_compat::apply_external_glsl_fixes`) for exactly this; a ShaderToy importer would add its own specific passes alongside the [[ISF]] ones.
- naga gives no per-statement "uses" query: finding which textures an ISF pass reads (`isf/src/buffer_reads.rs::textures_reached`) needed a hand-written walk of the branches that survive constant folding, and naga's GLSL frontend puts an expression for every global in every function, so only globals used as the image of an image operation count.
