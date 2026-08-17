# ISF Render Size Expressions

*2026 March 2*

## Problem

ISF multipass shaders can specify per-pass output sizes via math expressions in the `PASSES` metadata:
```json
{ "TARGET": "blurBuffer", "WIDTH": "$WIDTH/2.0", "HEIGHT": "$HEIGHT/2.0" }
{ "TARGET": "tinyBuffer", "WIDTH": "max(floor($WIDTH*0.02),1.0)" }
```

Previously all passes rendered at `ctx.render_size`. We needed:
1. Per-pass output size evaluation from these expressions
2. A math expression evaluator that handles `$WIDTH`, `$HEIGHT`, and `$inputVarName`
3. Smart version tracking (only re-render when referenced dependencies change)
4. A separate RENDERSIZE UBO per distinct expression pair (since several passes share all uniforms except render size)

## Decision 1: meval crate for math expression evaluation

Chose **meval 0.2** for evaluating ISF size expressions at runtime.

**Why**: Lightweight, pure Rust, supports all needed math functions (`floor`, `max`, `min`, etc.) and custom variables via context. Sufficient for ISF's simple arithmetic expressions.

**Alternatives rejected**:
- **fasteval**: More features than needed, larger dependency
- **Custom parser**: Over-engineering for simple expressions (`$WIDTH/2.0`, `floor($WIDTH*0.02)`)

## Decision 2: Parse-and-eval each frame (no pre-compiled closures)

Expressions are stored as preprocessed strings and evaluated each frame with `meval::eval_str_with_context`. We do NOT pre-compile closures.

**Why**: meval's `bindn()` API returns closures containing `Rc` (not Send+Sync) and borrows `&str` references that require `'static` lifetimes. Pre-compiling would require `unsafe impl Send/Sync` and `Box::leak`.

**Trade-off**: Slightly more CPU work per frame (re-parsing). Acceptable because these expressions are trivially small and evaluated at most once per distinct render size per frame. Expressions are validated at construction time (parse and discard) to catch syntax errors early.

## Decision 3: `$` replaced with `_v_` prefix

~~ISF expressions use `$` for variable references (`$WIDTH`, `$blurAmount`). meval doesn't support `$` in identifiers, so we preprocess: `$` -> `_v_`. This also avoids conflicts with meval built-in function names (e.g. if a variable were named `max`).~~

Superseded by `160-Placeholder Syntax.md`: an expression's placeholders are spelled `{name}` (the ISF frontend translates `$NAME` on import), and each one is rewritten to `_<index>` rather than to its name, so no author-supplied name reaches meval at all. The built-in-conflict problem is therefore gone structurally rather than avoided by a namespace, and the surviving `_` only stops a bare `0` from parsing as a number.

## Decision 4: Smart dependency tracking

*Superseded by [140-Render Size Expression as Generic Nodes.md](140-Render%20Size%20Expression%20as%20Generic%20Nodes.md): `$WIDTH`/`$HEIGHT` are ordinary named inputs now, so there is no `depends_on_render_size` flag - an expression depends on the render size exactly when a pin says it does, and the version derives from the pins like any other pure op.*

The compiler scans expressions for `$IDENTIFIER` patterns and records:
- `depends_on_render_size: bool` - true if `$WIDTH` or `$HEIGHT` appears, or if a dimension expression is `None` (defaults to render_size)
- `variables: Vec<VariableToInject>` - only the input variables actually referenced

Version tracking only hashes the relevant dependencies, so a shader with `WIDTH: "500"` (fixed size, no `$WIDTH`/`$HEIGHT`, no variables) will have `depends_on_render_size: false` and an empty variables list, meaning its render size never triggers cache invalidation.

## Decision 5: Separate RENDERSIZE UBO

Each distinct expression pair gets its own `RtnUniformBuffer` node containing a `vec2 RENDERSIZE` uniform. Passes sharing the same expressions reuse the same UBO node.

**Why**: The shader needs to know its own render size (for coordinate normalization). The main UBO used to have the global `RENDERSIZE` but per-pass sizes may differ. Creating separate UBOs avoids conflicts and naturally deduplicates when multiple passes share the same expression.

## Decision 6: No `RenderSizeDesc` enum, just `RenderSizeDesc` struct

*Superseded by [140-Render Size Expression as Generic Nodes.md](140-Render%20Size%20Expression%20as%20Generic%20Nodes.md): `RenderSizeDesc` is gone entirely - one `OpMathExpressionDesc` per dimension, each producing a float.*

Initially had `RenderSizeDesc::Default | Custom(IsfRenderSizeDesc)`. Simplified to a single `RenderSizeDesc` struct with `Default::default()` for the common case (`width: None, height: None, depends_on_render_size: true`).

**Why**: The enum added indirection for no benefit. `None` fields already represent "use global render_size". Every consumer had to match on both variants only to do the same thing.

## Decision 7: `VariableToInject` with separate expression name and blackboard ID

`RenderSizeDesc` stores `Vec<VariableToInject>` where each entry has:
- `name_in_expression`: the ISF NAME used in `$`-expressions (e.g. `blurAmount`)
- `blackboard_id`: the ID used to look up the variable's value in the blackboard

Currently both are `input.NAME`, but they will diverge when variable IDs start being derived from LABEL or prefixed.

## Decision 8: Uniform has a runtime pendant

`RtnUniformBuffer` stores `Vec<Uniform>` (runtime type) instead of `Vec<UniformDesc>` + parallel `Vec<Option<RenderSizeEvaluator>>`. Each `Uniform` has a `UniformSource` enum mirroring `UniformSourceDesc`, but the `RenderSize` variant holds the evaluator directly.

**Why**: The parallel vec was fragile - required indexing both in sync. The runtime pendant pattern makes each uniform self-contained with its own version/write methods.

