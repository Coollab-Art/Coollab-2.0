# ISF v1 and v2

*2026 March 6*

## Problem

ISF has two spec versions (1.0 and 2.0). The compiler only handled v2. Many shaders in the wild (especially from the Vidvox GitHub repo) are v1. Per the ISF spec, shaders without an `ISFVSN` field must be treated as v1.

## v1 -> v2 Differences

1. **Prefix rename**: `vv_FragNormCoord` -> `isf_FragNormCoord`, `vv_vertShaderInit()` -> `isf_vertShaderInit()`
2. **New uniforms introduced in v2 spec**: `TIMEDELTA`, `DATE`, `FRAMEINDEX` (but available in both v1 and v2 in practice - see decisions below)
3. **New function introduced in v2 spec**: `IMG_SIZE(image)` (also available in both v1 and v2 in practice)
4. **`PERSISTENT_BUFFERS` removed in v2**: v1 uses a top-level field (array or dict), v2 uses per-pass `PERSISTENT`/`FLOAT` fields
5. **New input types in v2**: `audio`, `audioFFT`
6. **New fields in v2**: `ISFVSN`, `VSN`
7. **Image filter/transition conventions** (`inputImage`, `startImage`/`endImage`/`progress`): But these conventions existed informally in v1 even though they were only formalized in v2. We will still handle them in v1 ISFs

## Decisions

### Version detection

~~`IsfVersion` enum (V1/V2). Missing ISFVSN -> V1. Future versions (>2.0.0) -> treat as V2 with a `tracing::warn!`.~~ *2026 November 10*: the enum is gone - every decision below made v1 and v2 load the same way, so nothing ever branched on it. What stays is the check: a version above 2.0.0 is loaded as 2.0 with a warning returned beside the parsed ISF (`parse_isf_version`). This way we don't break on hypothetical v3 shaders, but the user knows it might not work.

### `vv_` -> `isf_` prefix conversion

**Chosen**: Text replacement via existing `replace_keyword()`, applied unconditionally to both fragment and vertex code before any other processing - even for v2 shaders. Some real-world v2 ISFs (e.g. `rotate.vs` from VIDVOX) still use v1 identifiers like `vv_FragNormCoord`. Since the replacement is harmless on code that doesn't contain `vv_` identifiers, we always run it rather than gating on version.

### All builtins available in both v1 and v2

`TIMEDELTA`, `DATE`, `FRAMEINDEX`, and `IMG_SIZE` are available in both v1 and v2 shaders. This matches the official ISF implementation (VVISFKit), which defines all builtins regardless of version. We initially gated them to v2-only to prevent name conflicts with user-defined variables, but real-world v1 shaders (e.g. `color_diffusion_flow.fs`) use these builtins, so we match the reference implementation.

### PERSISTENT_BUFFERS resolved at parse time

**Chosen**: Parse `PERSISTENT_BUFFERS` in `isf.rs` and merge into `PASSES` vec immediately, so `compile_isf.rs` always sees v2-style passes. The field lives on `Meta` for deserialization but is consumed/cleared by `resolve_persistent_buffers()`.

**Alternative considered**: Handle `PERSISTENT_BUFFERS` in the compiler. Rejected because resolving at parse time is simpler and keeps the compiler free of v1 concerns.

`PERSISTENT_BUFFERS` supports two JSON formats (both handled by a custom deserializer):
- Array: `["bufA", "bufB"]`
- Dict: `{"bufA": {"FLOAT": true, "WIDTH": "$WIDTH/2"}}`

`uppercase_json_keys()` preserves buffer name keys (like it does for `IMPORTED` keys), since they're referenced in shader code.

### Real-world usage of PERSISTENT_BUFFERS

We searched GitHub and found zero ISF shaders using `PERSISTENT_BUFFERS`. The reference ISF runtime (VVISFKit) implements it but marks it as "ISF v1, deprecated and no longer in use now". All real-world persistent-buffer shaders use v2 per-pass syntax. Our support is purely defensive.
