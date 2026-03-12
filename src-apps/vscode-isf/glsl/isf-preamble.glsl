// ── ISF built-in uniforms ────────────────────────────────────────────────────
// These are automatically injected by the Coollab compiler into every ISF shader.

/** Output render size in pixels. Always available. */
uniform vec2 RENDERSIZE;

/** Elapsed time in seconds since the shader started. Always available. */
uniform float TIME;

/** Time delta since last frame, in seconds. ISF v2 only. */
uniform float TIMEDELTA;

/** Current frame index (0-based). ISF v2 only. */
uniform int FRAMEINDEX;

/** Current date/time: x=year, y=month, z=day, w=seconds since midnight. ISF v2 only. */
uniform vec4 DATE;

/** Per-pass index (compile-time constant, 0 for single-pass shaders). */
#define PASSINDEX 0

/** Normalized fragment coordinate in [0.0, 1.0], Y=0 at bottom. Always available. */
layout(location = 0) in vec2 isf_FragNormCoord;

/** ISF v1 compatibility alias for isf_FragNormCoord. */
#define vv_FragNormCoord isf_FragNormCoord

/** Fragment color output. Write your final color to this variable. */
out vec4 gl_FragColor;

// ── ISF image sampling functions ─────────────────────────────────────────────
// These are host-side macro expansions by the Coollab compiler, not real GLSL functions.
// Declared here as stubs so the GLSL language server does not report false errors.
// First argument is always the sampler name declared in INPUTS with TYPE='image'.

/** Sample `tex` at the current fragment's normalized coordinate. */
#define IMG_THIS_PIXEL(tex) texture(tex, isf_FragNormCoord)

/** Sample `tex` at the current fragment's normalized coordinate (alias for IMG_THIS_PIXEL). */
#define IMG_THIS_NORM_PIXEL(tex) texture(tex, isf_FragNormCoord)

/** Sample `tex` at the current fragment's normalized coordinate (alias for IMG_THIS_PIXEL). */
#define IMG_NORM_THIS_PIXEL(tex) texture(tex, isf_FragNormCoord)

/** Sample `tex` at a pixel coordinate `pos` (in pixels, not normalized). */
#define IMG_PIXEL(tex, pos) texture(tex, (pos) / RENDERSIZE)

/** Sample `tex` at a normalized coordinate `normPos` in [0.0, 1.0]. */
#define IMG_NORM_PIXEL(tex, normPos) texture(tex, normPos)

/** Get the size of `tex` in pixels as a vec2. ISF v2 only. */
#define IMG_SIZE(tex) vec2(textureSize(tex, 0))
