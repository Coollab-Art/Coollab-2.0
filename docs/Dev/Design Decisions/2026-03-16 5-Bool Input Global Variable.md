# Bool Input Global Variable

Supersedes the text-replacement approach described in `Unnamed UBO for ISF Inputs.md` (bool handling section) and makes `Bool Input Ifdef Conflict.md` obsolete.

## Problem

ISF bool inputs are stored as `uint` in the UBO (GLSL UBOs can't reliably store `bool`). The old approach used `replace_keyword()` to replace all occurrences of the bool name with `(name != 0u)`. This broke when a bool was named `r`, `g`, `b`, or `a` — struct field access like `srcPixel.r` became `srcPixel.(r != 0u)` because `.` isn't a word character, so the replacement treated `.r` as a standalone `r`.

## Alternatives Considered

### 1. Fix `replace_keyword()` to check for preceding dot (rejected)

Add `bytes[i-1] != b'.'` to the word-boundary check.

- Pro: one-line fix
- Con: leaves the fragile text-replacement approach in place — other edge cases could surface later

### 2. Global bool variable initialized in wrapper `main()` (chosen)

Name the UBO field `_coollab_bool_{name}`, declare `bool {name};` at global scope, initialize in the wrapper `main()`.

- Pro: eliminates text replacement for bools entirely — no more edge cases
- Pro: also fixes the `#ifdef` conflict (see `Bool Input Ifdef Conflict.md`) as a side effect, since the bool name is no longer in the UBO's unnamed scope

Originally rejected (in `Unnamed UBO for ISF Inputs.md`) because global initializers execute before `main()`, so they'd see uninitialized values. But `split_global_initializers()` (added the same day) already moves all global initializations into `main()`, resolving that concern.
