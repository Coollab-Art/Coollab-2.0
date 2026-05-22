# Dead Code Stripping for naga

*2026 March 16*

**Superseded:** This workaround was removed after fixing naga directly. See `42-Naga GLSL Fixes Upstreamed.md`.

## Problem

naga rejects GLSL code containing unreachable statements after `return` or `discard` within the same scope, reporting "Expression not visited by the appropriate statement". This is a naga limitation, not a GLSL error - GLSL compilers accept dead code silently.

Example from `clouds.fs`:
```glsl
return mix(s, n, inter.y);
return noise(nw(p));  // unreachable, naga rejects this
```

## Alternatives Considered

### 1. Configure naga to skip dead code validation
naga's `ValidationFlags` only covers bindings and capabilities - there is no flag to disable expression reachability checking. It's part of naga's core validation and cannot be selectively disabled.

### 2. Post-process the naga IR
Walk the parsed `naga::Module` before validation and remove unreachable statements from the AST. More complex, tightly coupled to naga internals, and would break if naga changes its IR structure.

### 3. Text-level preprocessing (chosen)
Strip dead code from the GLSL source before parsing, same pattern as `reorder_functions()` and `split_global_initializers()`. Simple, ~80 lines, decoupled from naga internals.

## Implementation Details

`strip_dead_code_after_return()` in `compile_isf.rs`, inserted after `reorder_functions()` and before `split_global_initializers()` in the pipeline.

### Key subtleties

**Conditional vs unconditional returns:** A `return` inside a braceless `if`/`else`/`for`/`while` body is conditional and must NOT trigger dead code stripping. Two patterns to handle:
- Same-line: `if (x) return y;`
- Multi-line: `if (x)\n  return y;`

Both are detected by checking if the line starts with a control-flow keyword, or if the previous line was a braceless control-flow header.

**Minimum depth tracking for `} else if` lines:** A line like `} else if (i == 1) {` first closes a scope (depth drops) then opens a new one (depth rises back). Using only the final depth would miss that we left the dead scope. Tracking the minimum depth reached during brace processing on each line solves this.

## If/else chain enhancement

The original version only stripped dead code after unconditional `return`/`discard`. It was later enhanced to also detect complete if/else chains where all branches return. Per-depth `ChainInfo` tracking determines when all branches of a chain have guaranteed returns AND a bare `else` covers the remaining path (only bare `else` counts, not `else if`). See `38-Default Returns for naga.md` for the full context.
