# Non-const Global Initializers in naga

## Context

GLSL allows global variable initializers that reference uniforms or other globals (`float speed = TIME * 2.0;`). naga's GLSL frontend correctly parses these but silently drops the initializers when they can't be lifted to const expressions. Coollab had an ~80-line text-level workaround (`split_global_initializers()`) that split these into bare declarations + assignments injected into a wrapper `main()`.

## Root cause

In `parser/declarations.rs`, when a global variable has a non-const initializer, the code tries `lift_up_const_expression()`. On failure, `.ok()` converts the error to `None` and `late_initializer` is forced to `None`. The initializer is silently lost.

For **local** variables in the same function, the exact same situation correctly uses `late_initializer = Some(init)`, which generates a `Store` statement that the entry point picks up. The infrastructure was already there -- it just wasn't wired up for globals.

## Fix

Changed the `else if ctx.external` branch to use the `late_initializer` path on lift failure instead of dropping the init. When `lift_up_const_expression()` fails, `decl_initializer = None` (so the `GlobalVariable` has no init, avoiding validator rejection) and `late_initializer = Some(expr)` (so a `Store` is emitted into the global init body). The existing `add_entry_point()` already injects this body at the start of the entry point, before calling `main()`.

No changes needed to the validator, backends, or entry point generation.

## Coollab workaround removal

With the naga fix in place, removed from Coollab:
- `split_global_initializers()`, `split_by_top_level_commas()`, `extract_glsl_type_from_first_declarator()`, and `SplitGlobalInitializers` (~120 lines + ~80 lines of tests)
- `bool_initializations` field from `ShaderCodeBuilder` and its injection into both wrapper `main()` functions

Bool inputs now use a global-scope initializer (`bool name = (_coollab_bool_name != 0u);`) instead of a separate declaration + wrapper-main assignment. This works because naga now correctly handles global initializers referencing UBO members.

## Future work

- The `#define` replacement workaround (naga can't handle GLSL built-in tokens as `#define` replacements) and `strip_bare_uniforms()` remain as Coollab-side naga workarounds
