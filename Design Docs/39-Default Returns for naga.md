# Default Returns for naga

*2026-03-16*

**Superseded:** This workaround was removed after fixing naga directly. See `43-Naga GLSL Fixes Upstreamed.md`.

## Problem

naga rejects non-void GLSL functions where control flow can reach the closing `}` without a `return` statement, reporting: `The 'return' expression None does not match the declared return type`. This is valid (though undefined) in GLSL. Common pattern in ISF shaders: a chain of `if`/`else if` without a final `else`, each branch returning a value.

## Alternatives Considered

### 1. Smart insertion with heuristics (not chosen)

Only insert a default return when the function "looks like" it might not return on all paths. Analyze the function body to detect if the last construct guarantees a return (e.g. ends with unconditional return or if/else-all-returning).

- Pro: Doesn't insert unnecessary dead code
- Con: Needs careful heuristics (distinguish if-with-else from if-without-else, braced vs braceless, etc.)
- Con: Two responsibilities in one function (detection + insertion)

### 2. Blind insertion + enhanced dead code stripper (chosen)

Insert `return <zero>;` before the closing `}` of ALL non-void functions, then let the dead code stripper clean up unnecessary ones.

- Pro: Insertion logic is trivial (no analysis needed)
- Pro: The stripper enhancement is independently useful
Chosen because the user preferred separating concerns: insertion is simple, cleanup is the stripper's job.

## Implementation

### `add_default_returns()`

Iterates bytes at global scope, detects function definitions via the `(` -> `)` -> `{` pattern, extracts the return type by reading backwards from the function name. For non-void functions with a known GLSL type, inserts `return <zero>;` before the closing `}`.

Zero-value mapping covers: float, int, uint, bool, vec/ivec/uvec/bvec 2/3/4, mat 2/3/4. Unknown types (user-defined structs) are skipped.

### Enhanced `strip_dead_code_after_return()`

Added if/else chain tracking to detect when all branches of a complete if/else chain return, making subsequent code dead. Per-depth `ChainInfo` tracks: is a chain active, have all branches returned, does the chain include a bare `else`.

Key distinction: only a bare `else` counts as covering all remaining paths. `else if` is another conditional branch that doesn't guarantee coverage. This was a bug that caused incorrect dead-code stripping of needed returns in shaders like `shape_morph_feedback_mask.fs` (long `if`/`else if` chain without final `else`).

### Pipeline order

```
add_default_returns()           // blindly adds returns to all non-void functions
strip_dead_code_after_return()  // cleans up both existing dead code and dead returns added by add_default_returns()
```

A single strip pass after `add_default_returns` is sufficient — it handles both original dead code and unnecessary default returns in one go.

## Future Work

- Support user-defined struct return types (would need a way to construct a zero-value, e.g. `TypeName(0)`)
- The same-line `} else if (x) return y;` pattern detection could be more robust for deeply nested cases
