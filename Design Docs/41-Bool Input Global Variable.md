# Bool Input Global Variable

*2026 March 16*

Supersedes the text-replacement approach described in `22-Unnamed UBO for ISF Inputs.md` (bool handling section) and makes `35-Bool Input Ifdef Conflict.md` obsolete.

## Problem

ISF bool inputs are stored as `uint` in the UBO (GLSL UBOs can't reliably store `bool`). The old approach used `replace_keyword()` to replace all occurrences of the bool name with `(name != 0u)`. This broke when a bool was named `r`, `g`, `b`, or `a` — struct field access like `srcPixel.r` became `srcPixel.(r != 0u)` because `.` isn't a word character, so the replacement treated `.r` as a standalone `r`.

## Alternatives Considered

### 1. Fix `replace_keyword()` to check for preceding dot (rejected)

Add `bytes[i-1] != b'.'` to the word-boundary check.

- Pro: one-line fix
- Con: leaves the fragile text-replacement approach in place — other edge cases could surface later

### 2. Global bool variable initialized in wrapper `main()` -> now global-scope initializer (chosen)

Name the UBO field `_coollab_bool_{name}`, declare `bool {name} = (_coollab_bool_{name} != 0u);` at global scope.

- Pro: eliminates text replacement for bools entirely — no more edge cases
- Pro: also fixes the `#ifdef` conflict (see `35-Bool Input Ifdef Conflict.md`) as a side effect, since the bool name is no longer in the UBO's unnamed scope

Originally this required splitting the declaration and initialization (declare at global scope, initialize in wrapper `main()`), because naga dropped non-const global initializers. After fixing naga to handle them correctly (see `45-Non-const Global Initializers in naga.md`), the initialization is now done directly at the global declaration site.
