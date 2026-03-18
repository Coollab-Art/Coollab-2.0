# Naga GLSL Fixes Upstreamed

## Context

Coollab's compiler had ~500 lines of text-level preprocessing to work around two naga bugs where naga rejects valid GLSL. We fixed both directly in our naga fork and removed the Coollab workarounds. This supersedes `Dead Code Stripping for naga.md` and `Default Returns for naga.md`.

## Fix 1: Dead code after return/discard

### Problem

naga's GLSL parser continues parsing statements after `return`/`discard`, creating expressions in the Arena, then culls the statements via `ctx.body.cull()`. The expressions remain orphaned, and the validator rejects them as `UnvisitedExpression`.

### Alternatives

1. **Post-process naga IR** to remove orphaned expressions — tightly coupled to naga internals.
2. **Skip parsing after terminator** (chosen) — in `parse_compound_statement()`, after a terminator is recorded, consume tokens to the matching `}` without lowering to IR. Prevents orphaned expressions entirely. ~15 lines added to naga.

### Scope decision

Dead code after complete if/else chains (where all branches return) does NOT cause naga validation errors — statements aren't culled in that case, so expressions stay visited. The user confirmed this was out of scope for the naga fix.

## Fix 2: Non-void functions without return on all paths

### Problem

naga's `ensure_block_returns()` inserts bare `Return { value: None }` at the end of blocks that don't terminate. For non-void functions, the validator rejects this type mismatch. The GLSL spec (6.1) says missing returns in non-void functions are undefined behavior, not an error.

### Alternatives

1. **Modify `ensure_block_returns()` to accept a return type** — this function is used by both the GLSL and WGSL frontends. For WGSL, bare `return;` in non-void functions is already a language error, so inserting zero values there would hide bugs. Changing the signature ripples through all callers.
2. **Patch bare returns after `ensure_block_returns()`** (chosen) — in `add_function()`, create a `ZeroValue` expression and recursively replace `Return { value: None }` with `Return { value: Some(zero) }`. Only applies to the GLSL frontend where the spec permits it. ~20 lines added to naga.

We chose patching because `ensure_block_returns()` is shared with the WGSL frontend where we don't want this behavior, and it lacks access to the expression arena.

## Future work

- The remaining Coollab workarounds (forward declarations, global initializers, bare uniforms) could also be fixed in naga
- Forward declarations would be the biggest win (~400 lines in `reorder_functions.rs`)
