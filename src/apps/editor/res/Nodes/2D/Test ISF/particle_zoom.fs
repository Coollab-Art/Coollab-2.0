/*{
    "CREDIT": "by mojovideotech",
    "CATEGORIES": [
        "Generator"
    ],
    "DESCRIPTION": "",
    "INPUTS": [
        {
            "MAX": [1.5, 1.5],
            "MIN": [-0.5, -0.5],
            "NAME": "mouse",
            "DEFAULT": [0.5, 0.5],
            "TYPE": "point2D"
        },
        {
            "NAME": "density",
            "TYPE": "float",
            "DEFAULT": 0.05,
            "MIN": 0.0005,
            "MAX": 0.1
        },
        {
            "NAME": "shape",
            "TYPE": "float",
            "DEFAULT": 0.125,
            "MIN": 0.0001,
            "MAX": 0.9
        },
        {
            "NAME": "speed",
            "TYPE": "float",
            "DEFAULT": 0.03,
            "MIN": -0.1,
            "MAX": 0.1
        },
        {
            "NAME": "Tau",
            "TYPE": "float",
            "DEFAULT": 11,
            "MIN": 2,
            "MAX": 100
        }
    ]
}*/

// ParticleZoom by mojovideotech
// http://glslsandbox.com/e#24972.0

#ifdef GL_ES
precision mediump float;
#endif

// --- DETERMINISTIC HASH FUNCTIONS ---
uint uint_hash_1D_to_1D(uint seed) {
    seed += (seed << 10u); seed ^= (seed >> 6u);
    seed += (seed << 3u);  seed ^= (seed >> 11u);
    seed += (seed << 15u); return seed;
}
uint uint_hash_2D_to_1D(uvec2 seed) {
    return uint_hash_1D_to_1D(seed.x ^ uint_hash_1D_to_1D(seed.y));
}
float float_0_to_1_from_uint(uint x) {
    const float UINT_MAX_AS_FLOAT = 4294967295.;
    return float(x) / UINT_MAX_AS_FLOAT;
}
// ------------------------------------

// Replaced original fract(sin(...)) noise with deterministic bitwise hashing for cross-GPU consistency.
float ran(vec2 seed) { return float_0_to_1_from_uint(uint_hash_2D_to_1D(floatBitsToUint(seed))); }

float Cell(vec2 coord) {
  vec2 cell = fract(coord) * vec2(.5, 2.) - vec2(.1, .5);
  return (1. - length(cell * 2. - 1.)) * step(ran(floor(coord)), density) * 5.;
}

void main(void) {

  vec2 p = gl_FragCoord.xy / RENDERSIZE - mouse;
  p.x *= RENDERSIZE.x / RENDERSIZE.y;

  float a = fract(atan(p.x, p.y) / Tau);
  float d = length(p);

  vec2 coord = vec2(pow(d, shape), a) * 256.;
  vec2 delta = vec2(-TIME * speed * 256., 1.0);

  float c = 0.;
  for (int i = 0; i < 8; i++) {
    coord += delta;
    c = max(c, Cell(coord));
  }

  gl_FragColor = vec4(c * d);
}