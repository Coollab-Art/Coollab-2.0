# Sampler Alias Scope Resolution

*2026 August 22*

*Status: implemented.*

`sampler_alias` rewrites a bare image name into the combined constructor the split texture/sampler bindings need - `iChannel0` -> `sampler2D(iChannel0CoollabTexture, iChannel0CoollabSampler)` - so an image can be passed as a `sampler2D` value to a user function (`41-Sampler Alias and Inline Y-Flip.md`). It matched by name, and `79-GLSL AST.md` justified that on the grounds that a shader never declares a local named like an image, those names being reserved by ISF convention.

That reasoning covers ISF *input* names. It does not cover `PASSES` targets, which the shader author names freely and may reuse. `time_glitch_rgb.fs` (VIDVOX) does exactly that, in every one of its nine passes:

```glsl
vec4 lastRow = IMG_PIXEL(lastRow, vec2(0.5));   // the macro means the buffer
if (lastRow.x == 0.0) { ... }                   // the local vec4
```

The alias rewrote both occurrences, so `lastRow.x` became `sampler2D(...).x` and naga rejected it with `Can't lookup field on this type "x"` - pointing at generated GLSL rather than at the shader, with no Coollab-side diagnostic naming the real cause.

## Alternatives considered

**Renaming the images up front, so nothing can collide.** The first thing to reach for, and it cannot work: the conflict is one identifier *text* denoting two different things, so any by-name rename maps both occurrences alike - rename the image to `_coollab_img_lastRow` and the local's declaration and its `.x` uses are renamed identically, collision intact. Renaming only the local's occurrences requires knowing which occurrences are the local, which is the scope analysis the rename was meant to avoid. The authored name also has to survive, because user code addresses the buffer by it through `IMG_PIXEL`.

**Excluding `PASSES`-target names from the alias list.** Attractive because it needs no AST analysis at all and encodes a real distinction - the alias exists for Shadertoy-style ports passing an *input* (`iChannel0`) to a helper, and a buffer target is only ever read through `IMG_*`. It also splits the flat `image_names` into inputs vs buffers, which is arguably worth having anyway. Rejected because it fixes only the collision we happened to hit: a local named after an *input* breaks identically.

**Skipping any name the shader declares anywhere in the translation unit.** A whole-shader declared-name scan, no scope stack, and it strictly dominates the previous option (it covers inputs and targets alike). Rejected on the hole the user identified: a name can be shadowed by a local in one function *and* be a genuine sampler argument in another, and then exactly one of the two occurrences must be rewritten. No name-list filter can express that, because the decision differs per occurrence rather than per name. `glsl_transforms.rs`'s `shadowed_in_one_function_and_sampled_in_another` test is that case, and it is why the pass resolves scopes at all.

**Hand-walking the statement skeleton, vs. a general scope-aware traversal.** Real lexical resolution had looked disproportionate because glsl-lang has no resolver and its visitor is pre-order only - the hook fires, the traversal descends, and nothing runs afterwards, so there is no exit hook to pop a scope on. What makes it cheap is that only **statements** introduce scopes: hand-walk the 8-variant `StatementData` skeleton with an explicit scope stack, and hand every *expression* subtree back to a plain `VisitorMut`. That split is exact rather than approximate, because a GLSL expression can never introduce a declaration, so the scope cannot change while descending one. The residual risk - a node kind the walk fails to enumerate - degrades safely: the bare image name survives to naga as an unknown identifier, which is a loud compile error, never a wrong render.

**The walk lives in `glsl::scoped_rewrite`, not in the ISF pass.** Nothing about tracking scopes is ISF-specific; only the `image_names` lookup and the `sampler2D(...)` replacement are. So it went to the generic layer of the two-layer split `79-GLSL AST.md` set up, as `rewrite_unshadowed_variables(translation_unit, rewrite)` taking a `Fn(&str) -> Option<Expr>` closure - which left `sampler_alias` about a dozen lines. Keeping it inside `isf::glsl_transforms` was the alternative, and would have been a smaller diff; rejected because the scope tests then had to run through `apply_image_passes` (the ISF entry point) to reach the walker, so the generic rules and the ISF specifics could only be asserted together. Split as it is, `scoped_rewrite`'s tests drive the walker with a trivial rewrite closure and `glsl_transforms`' remaining ones cover what only ISF can show: the `IMG_*` interaction and the binding spelling. The closure shape also turned out simpler than the struct-with-image-names it replaced, so this is not generality bought at a cost.

**`expand_image_calls` stays by-name, deliberately.** The two passes now disagree on the same question, which reads like an oversight and isn't. `IMG_PIXEL`/`IMG_NORM_PIXEL`/`IMG_SIZE` are ISF *preprocessor* macros, so the image wins over any shadowing local - which is precisely what makes `vec4 lastRow = IMG_PIXEL(lastRow, ...)` mean what its author intended. Making that pass scope-aware too would break the shader this post-mortem is about.

**A declaration's initializer resolves in the enclosing scope - as a caller-chosen parameter, not a baked-in default.** Follows from the above: the initializer of `vec4 lastRow = IMG_PIXEL(lastRow, ...)` has to read the image, because the macro pasted that name in before any GLSL scoping applied. Strict GLSL says the opposite - a declared name is in scope inside its own initializer - which only matters for the degenerate `int a = a;`. Since the walk is generic machinery, hard-coding either answer would have hidden a semantic choice from callers who might reasonably want the other, so it is an `InitializerScope` argument (an enum, not a bool - the variants read at the call site). `IncludesDeclaredNames` has no production caller today and carries an `#[allow(dead_code)]`; that is the accepted cost of making the ISF pass name its choice out loud.

**Walking a block's statements strictly in order, vs. collecting its declarations first.** Pre-collecting is the natural implementation and is correct for a language with hoisting. GLSL has none, so a use *above* a shadowing declaration in the same block still refers to the image and must be aliased. Getting this backwards is silent, so `a_use_above_a_shadowing_declaration_is_still_rewritten` pins it.
