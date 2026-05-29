Researched during the [[ISF]] compiler split (see `78-ISF Compiler Split.md`) but explicitly deferred — the structural refactor stayed text-based for now to keep the PR focused. With the split done, the scope is clearly localised.

## Files affected

- `src/packages/compiler/src/glsl/source.rs` — byte-level utilities (`strip_glsl_comments`, `replace_keyword`, `find_matching_paren`, `find_top_level_comma`, `first_top_level_arg`, `there_is_keyword_at`, `check_for_non_ascii`).
- `src/packages/compiler/src/glsl/external_compat.rs` — OpenGL → Vulkan fixes (`opengl_to_vulkan_compat`, `opengl_to_vulkan_compat_vertex`, `strip_bare_uniforms`, `assign_varying_locations`, `flip_y_in_texture_calls`, `has_varying_declarations`), plus the bundled entry point `apply_external_glsl_fixes`.
- `src/packages/compiler/src/isf/macros.rs` — ISF-specific macro expansion (`expand_isf_image_calls`, `isf_v1_to_v2_compat`, the `IMG_NORM_PIXEL` / `IMG_PIXEL` / `IMG_SIZE` / `texture2DRect` pattern table, `_imgRect` vec4 substitution, sampler aliasing).

All three carry preserved `// TODO(ISF): bytes[i] as char corrupts non-ASCII` breadcrumbs pointing at this work.

## Why bother

- ~30 full-source byte-level traversals per ISF compile today (multiple `replace_keyword` passes + `expand_isf_image_calls`'s `7 patterns × N image_names` inner loop + `flip_y_in_texture_calls` for both `texture2D` and `texture`). One-shot at shader load, not per-frame — not a measured bottleneck.
- The `bytes[i] as char` pattern in `replace_keyword` / `expand_single_pattern` / `flip_y_in_texture_calls` re-encodes non-ASCII bytes exponentially. Currently safe because comments are stripped first (see `26-Early Comment Stripping.md`), but an AST pass that walks the source once would eliminate the hazard.
- The text-based hacks have grown a documentation trail: `21-ISF Image Sampling Macro Expansion.md`, `26-Early Comment Stripping.md`, `35-Function Reordering for Forward Declarations.md`, `36-Dead Code Stripping for naga.md`, `39-Bare Uniform Stripping.md`, `41-Sampler Alias and Inline Y-Flip.md`, `45-Matrix Varying Decomposition in naga.md`. Each is a fix that an AST would express more naturally.

## Candidate crates

- `glsl-lang` (alixinne/glsl-lang on GitHub) — LALR parser for GLSL 4.x with partial preprocessor support, documented re-written GLSL transpiler, can parse → modify AST → emit GLSL. Most active option.
- `glsl` (Dimitri Sabadie, v7.0.0) — GLSL 450/460 parser with AST, can fold back to GLSL (originally for minification). Less actively maintained.
- [[naga]] — parses GLSL but only emits WGSL/SPIR-V, no GLSL backend, can't round-trip. So we still need a separate AST library even though we already depend on naga.

## Constraints any AST replacement must honour

- `26-Early Comment Stripping.md`: comments must be stripped before any byte-level transform; an AST pass implicitly handles this since the lexer skips comments.
- `21-ISF Image Sampling Macro Expansion.md`: ternary image selection (`IMG_THIS_PIXEL(cond ? texA : texB)`) is NOT supported in the official ISF implementation — string-based expansion can't handle it and the architectural constraint carries over to AST too (GLSL forbids ternary on opaque sampler types).
- `39-Bare Uniform Stripping.md`: only ~1 shader in the wild uses bare uniforms; not load-bearing for the migration decision.
- `41-Sampler Alias and Inline Y-Flip.md`: sampler parameters passed through functions need splitting at the AST level (naga's GLSL parser already handles part of this, see `42-Naga GLSL Fixes Upstreamed.md`); Y-flip indirection (not inlining the coord expression) is critical for complex coord expressions.

## Open questions

- Does `glsl-lang` actually parse every shader in `src/apps/tests/test-files/isf/`? Real-world ISF has quirks — the JSON metadata is handled separately by `isf::parse`, but the GLSL body is what we'd parse here.
- Do we keep `glsl/source.rs` byte-level utils as a fallback for the parts an AST library can't handle, or commit fully to AST?
- Does this open the door to a [[ShaderToy]] importer that reuses [[Compiler]]'s [[ISF]] infrastructure?
