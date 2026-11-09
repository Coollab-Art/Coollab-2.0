# Early Comment Stripping in ISF Compilation

*2026 March 8*

> **Largely moot since `79-GLSL AST.md`.** The external-GLSL pipeline now preprocesses
> with glsl-lang up front; its lexer strips comments and handles non-ASCII natively, so
> the `strip_glsl_comments` byte pass (and its `bytes[i] as char` blow-up) is gone.

## Problem

Compiling `soft_blur.fs` caused the application to freeze. The ISF file contained an en-dash (`–`, 3 UTF-8 bytes) in a GLSL comment.

The byte-level text processing functions (`expand_single_pattern`, `replace_keyword`) use `result.push(bytes[i] as char)` to copy non-matching bytes. This reinterprets each raw byte as an individual Unicode code point, which re-encodes as a longer UTF-8 sequence (e.g. `0xE2` -> U+00E2 `â` -> 2 UTF-8 bytes `0xC3 0xA2`). Every non-ASCII byte doubles in size per pass.

With ~30 passes in `expand_isf_image_calls` (10 patterns x 3 image names), the 3 original non-ASCII bytes grow to `3 * 2^30 ~ 3 GB`, exhausting memory.

## Alternatives Considered

### 1. Fix `bytes[i] as char` in all byte-level functions

Use `Vec<u8>` instead of `String` as the result buffer, copying raw bytes verbatim.

- Pro: Fixes the root cause everywhere, handles arbitrary non-ASCII in any position
- Con: More invasive change; GLSL only allows ASCII in non-comment code anyway, so non-ASCII bytes in comments are the only real concern

### 2. Strip GLSL comments at the start of the pipeline (chosen)

Call `strip_glsl_comments()` on fragment and vertex code immediately after ISF parsing, before any other text processing.

- Pro: Simple one-line fix; removes the problematic bytes before they reach any processing function; `verify_ascii_outside_comments` already ensures remaining code is pure ASCII; no need to audit every byte-level function
- Con: Comments are lost, which could mess up error line numbers (not a problem since we display the compiled code on errors, not the original source)

## Notes

- `build_shader_code()` previously re-stripped `isf.code` internally for builtin detection; it now receives the already-stripped code as a parameter, which also fixes a latent v1 bug where it was checking the pre-compat code.
