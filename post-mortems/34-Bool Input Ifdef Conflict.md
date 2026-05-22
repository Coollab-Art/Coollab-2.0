# Bool Input #ifdef Conflict

*2026 March 15*

## Problem (historical)

When an ISF shader has a bool INPUT named e.g. `MOTIONBLUR`, and the shader code also contains `#ifdef MOTIONBLUR`, the old text-replacement approach (`apply_bool_replacements()`) would turn it into `#ifdef (MOTIONBLUR != 0u)` which is invalid GLSL.

This problem no longer exists: bool inputs are now handled via global variable declarations initialized in the wrapper `main()`, so no text replacement is needed. See `22-Unnamed UBO for ISF Inputs.md` for the current approach.

## Previous Alternatives Considered

### 1. Convert `#ifdef` to runtime `if` blocks (rejected)

Would convert `#ifdef MOTIONBLUR` into `if (MOTIONBLUR) {` before the bool replacement runs, making the feature actually toggleable at runtime.

- Pro: the bool INPUT would actually control the `#ifdef` block
- Con: more complex (nesting stack, `#else`/`#endif` tracking, edge cases with global-scope `#ifdef`)
- Con: `#ifdef` for bool inputs is not part of the official ISF spec, so we shouldn't have to support it

### 2. Skip bool replacement on preprocessor lines (previously chosen, now obsolete)

`apply_bool_replacements()` processed code line-by-line and skipped lines starting with `#`.

- Pro: minimal change, trivial to understand
