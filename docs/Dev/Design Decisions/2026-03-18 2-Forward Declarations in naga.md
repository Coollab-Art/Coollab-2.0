# Forward Declarations in naga

## Context

naga's GLSL frontend did a single-pass parse, rejecting calls to functions defined later in the source ("Unknown function"). Coollab had a ~500-line text-level workaround (`reorder_functions.rs`) that topologically sorted function definitions before passing GLSL to naga. We fixed this directly in naga, removing the workaround. See also `Function Reordering for Forward Declarations.md` (the old workaround design doc, now superseded).

## Approach: two-phase parse

The GLSL frontend now parses the source twice:

- **Phase 1 (CollectSignatures):** Parses all top-level declarations normally (types, globals, structs), but when encountering a function definition body, registers it as a prototype and skips the body tokens. Result: `lookup_function` contains signatures for ALL functions before any body is parsed.
- **Phase 2 (ParseBodies):** Re-lexes the same source. Skips non-function declarations (already processed in phase 1). For function definitions, parses bodies normally and calls `add_function()`, which upgrades the prototype.

After phase 2, a topological sort reorders functions in the module's arena so callees have lower handles than callers (required by naga's IR validator).

## Alternatives considered

### Restructure GLSL frontend like the WGSL frontend

The WGSL frontend uses a three-phase pipeline: parse to AST with unresolved dependencies, topological sort via DFS, then lower to IR in dependency order. This is the ideal architecture but would be a massive rewrite of the GLSL frontend, which builds IR inline during parsing (no intermediate AST).

### Single-pass with deferred function call resolution

Parse everything in one pass but defer resolving function calls — validate after parsing. Rejected because naga builds IR inline during parsing: `Statement::Call` needs a `Handle<Function>` immediately, which requires the callee to already be registered.

### Collect function body tokens in phase 1, replay in phase 2

Instead of re-lexing the source, buffer all tokens of each function body during phase 1 and replay them in phase 2. Would avoid re-lexing overhead, but requires either changing `ParsingContext` to accept a token iterator or creating a fake `Lexer` from saved tokens. More infrastructure changes for marginal benefit.

### Relax the naga IR validator's topological ordering constraint

Remove the `check_dep` check for functions in the validator. Rejected because some backends may rely on topological ordering when iterating functions in arena order. The topological sort is cheap (DFS + arena rebuild) and keeps the IR invariant intact.

## Key decisions

**Two-phase is always on**: No opt-in flag. Phase 1 is fast (skips function bodies) and phase 2 skips non-function declarations. Overhead is minimal for shaders without forward references since the topological sort early-returns when functions are already in order.

**Re-lex the source for phase 2**: Each phase creates its own `Lexer` from the same source string. Spans are byte offsets into the source so they stay correct across phases. Simpler than saving and replaying tokens.

**Global init state preserved across phases**: Phase 1's global Context accumulates initialization code (body + expressions) for global variables. This is extracted before dropping the Context, then injected into a fresh Context used for `add_entry_point`. Phase 2's global Context doesn't accumulate meaningful state since non-function declarations are skipped.

**`add_prototype` tolerates duplicates**: Changed from error to silent no-op when an identical prototype already exists. This handles the case where phase 1 registers a prototype for both an explicit forward declaration and the corresponding definition. Also more GLSL-spec-correct (redeclarations are allowed).

**Post-parse topological sort**: Functions are registered in `module.functions` during phase 1 in source order, which may not be topological. After phase 2, `sort_functions_topologically()` reorders the arena via DFS post-order and remaps all `Handle<Function>` references (`Statement::Call`, `Expression::CallResult`, `lookup_function` overloads).

## Bugs fixed along the way

**Unnamed function parameters dropped**: `parse_function_args` had a pre-existing bug where unnamed parameters at the end of the args list (e.g. `void foo(vec3)`) were silently dropped — the `RightParen` case fell through to `break` without adding the parameter. Fixed by adding an explicit `TokenValue::RightParen` match arm.

## Future work

- ~~The remaining Coollab workaround that could be fixed in naga: global initializers (`split_global_initializers()`)~~ Done, see `Non-const Global Initializers in naga.md`
