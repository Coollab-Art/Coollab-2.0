# Bare Uniform Stripping

*2026 March 16*

## Problem

Some ISF shaders declare bare uniforms like `uniform vec4 MOUSE;` directly in their code. naga rejects these because Vulkan GLSL requires `layout(binding=X)` on all uniform declarations. The official ISF implementation (VVISFKit) accepts them but never passes data to them, so they always stay at zero.

## Alternatives Considered

### 1. Replace with zero-initialized globals using type-specific constructors

Transform `uniform vec4 MOUSE;` into `vec4 MOUSE = vec4(0.0);`, generating the correct zero constructor for each GLSL type.

- Con: Requires parsing the GLSL type to generate the right zero value (`vec4(0.0)` vs `0` vs `0.0` etc.)

### 2. Strip the `uniform` keyword, leaving a bare global declaration (chosen)

Transform `uniform vec4 MOUSE;` into `vec4 MOUSE;`. GLSL zero-initializes globals by default.

- Pro: No type parsing needed — just remove the keyword

## Implementation

`strip_bare_uniforms()` runs line-by-line after comment stripping and v1-to-v2 compat, before built-in uniform detection. It identifies bare uniform lines by checking: starts with `uniform` (word boundary), ends with `;`, does not contain `{` (which would indicate a uniform block). Applied to both fragment and vertex code.

## Notes

- Only one shader currently triggers this: `phreax_blue_lotus.fs` (declares `uniform vec4 MOUSE;`)
- Multi-line bare uniform declarations are not handled - none have been encountered in practice
