// ── ISF v2-only built-ins ────────────────────────────────────────────────────

/** Normalized fragment coordinate in [0.0, 1.0], Y=0 at bottom. */
layout(location = 0) in vec2 isf_FragNormCoord;

/** Time delta since last frame, in seconds. */
uniform float TIMEDELTA;

/** Current frame index (0-based). */
uniform int FRAMEINDEX;

/** Current date/time: x=year, y=month, z=day, w=seconds since midnight. */
uniform vec4 DATE;

/** Get the size of `tex` in pixels as a vec2. */
#define IMG_SIZE(tex) vec2(0.)
