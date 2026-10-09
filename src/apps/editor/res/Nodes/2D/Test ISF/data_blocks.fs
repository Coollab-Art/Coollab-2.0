/*{
    "CREDIT": "AxiomCrux.net",
    "DESCRIPTION": "Data Patterns",
    "CATEGORIES": [
        "generator",
        "2d"
    ],
    "INPUTS": [
        {
            "NAME": "grid",
            "TYPE": "point2D",
            "MIN": [6, 6],
            "MAX": [50, 50],
            "DEFAULT": [45, 50]
        },
        {
            "NAME": "grid2",
            "TYPE": "point2D",
            "MIN": [6, 6],
            "MAX": [50, 50],
            "DEFAULT": [6, 50]
        },
        {
            "NAME": "center",
            "TYPE": "point2D",
            "MIN": [-1, -1],
            "MAX": [1, 1],
            "DEFAULT": [0, 0]
        },
        {
            "NAME": "curve",
            "TYPE": "point2D"
        },
        {
            "NAME": "shift",
            "TYPE": "float",
            "MIN": 0,
            "MAX": 1,
            "DEFAULT": 0.2
        },
        {
            "NAME": "density",
            "TYPE": "float",
            "MIN": -900,
            "MAX": 1800,
            "DEFAULT": 270
        },
        {
            "NAME": "rate",
            "TYPE": "float",
            "MIN": -3,
            "MAX": 3,
            "DEFAULT": -0.05
        },
        {
            "NAME": "seed",
            "TYPE": "float",
            "MIN": 8,
            "MAX": 233,
            "DEFAULT": 71.34
        },
        {
            "NAME": "offset",
            "TYPE": "float",
            "DEFAULT": -0.05,
            "MIN": -0.051,
            "MAX": 10
        },
        {
            "NAME": "polar_on",
            "TYPE": "bool"
        }
    ]
}*/

#ifdef GL_ES
precision highp float;
#endif
#define TWO_PI 6.28318530718
#define seed2 seed + 218.0
#define seed1 seed + 3578.1
#define seed3 seed + 45378.0
#define offset1 (offset < 5.0) ? offset * 5.1 : 1.0
#define offset2 (offset > 5.0) ? (offset - 5.0) * 0.01 : 0.0
///////////////////////////////////////////
// based on :www.patriciogonzalezvivo.com/2015/thebookofshaders/10/ikeda-03.frag
// from :thebookofshaders.com  by Patricio Gonzalez Vivo
///////////////////////////////////////////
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
// The seeds are user inputs, so they go into the hash: changing one still changes the pattern.
float ranf(in float x) {
    return float_0_to_1_from_uint(uint_hash_1D_to_1D(floatBitsToUint(x)));
}
float rant(in vec2 st) {
    uvec2 seeds = uvec2(floatBitsToUint(seed1) ^ floatBitsToUint(seed3), floatBitsToUint(seed2));
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(floatBitsToUint(st) ^ seeds));
}
float random(in float x) {
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(uvec2(floatBitsToUint(x), floatBitsToUint(seed))));
}
float random(in vec2 st) {
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(floatBitsToUint(st) ^ uvec2(floatBitsToUint(seed))));
}
float pattern(vec2 st, vec2 v, float t) {
    vec2 p = floor(st + v);
    return step(t, rant(100. + p * .000001) + ranf(p.x) * 0.5);
}
mat2 rotate2d(float _angle) {
    return mat2(cos(_angle), -sin(_angle), sin(_angle), cos(_angle));
}
float randomChar(vec2 outer, vec2 inner) {
  // float grid = grid.x;
    vec2 margin = grid2; // vec2(xScale,yScale);
    vec2 borders = step(margin, inner) * step(margin, 1. - inner);
    vec2 ipos = floor(inner * grid.x);
    vec2 fpos = fract(inner * grid.y);
    return step(0.5, random(outer * 64. + ipos)) * borders.x * borders.y *
        step(shift, fpos.x) * step(shift, fpos.y);
}
void main() {
    vec2 st = gl_FragCoord.xy / RENDERSIZE.xy;
    st.x *= RENDERSIZE.x / RENDERSIZE.y;
  // st -= vec2(0.5 * RENDERSIZE.x/RENDERSIZE.y, 0.5);
    st -= center;

    vec2 polar;
  // st -= 0.5;
    polar.x = atan(st.x - 0.5, st.y - 0.5) * 5.;
    polar.y = length(st - 0.5);
    st = polar_on ? mix(st, polar, curve) : st;

    st *= grid;

    vec2 ipos = floor(st);
    vec2 fpos = fract(st);

  //    ipos -= vec2(0.,floor(TIME*rate*random(ipos.x+1.)));

    vec2 vel = vec2(TIME * rate * max(grid.x, grid.y));
  // st *= grid2;
    vel *= vec2(-1., 0.0) * ranf(1.0 + ipos.y);
    vel *= grid2;
    vec2 off1 = vec2(offset1, 0.);
    vec2 off2 = vec2(offset2, 0.);

    vec3 color = vec3(0.0);
    color.r = pattern(st + off1, vel, 0.5 + density / RENDERSIZE.x);
    color.g = pattern(st, vel, 0.5 + density / RENDERSIZE.x);
    color.b = pattern(st - off2, vel, 0.5 + density / RENDERSIZE.x);
    color *= step(shift, fpos.y);
    gl_FragColor = vec4(color, 1.0);
}