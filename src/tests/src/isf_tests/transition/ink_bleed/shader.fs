/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "Coollab (MIT)",
    "DESCRIPTION": "The wipe boundary is fractal noise rather than a line, so the new image creeps in as tendrils that reach ahead of the front and leave islands behind it, the way ink spreads through paper. The edge burns as it travels.",
    "INPUTS": [
        {
            "NAME": "startImage",
            "TYPE": "image"
        },
        {
            "NAME": "endImage",
            "TYPE": "image"
        },
        {
            "DEFAULT": 0,
            "MAX": 1,
            "MIN": 0,
            "NAME": "progress",
            "TYPE": "float"
        },
        {
            "DEFAULT": 4,
            "MAX": 20,
            "MIN": 1,
            "NAME": "scale",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.55,
            "MAX": 1,
            "MIN": 0,
            "NAME": "tendrils",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.09,
            "MAX": 0.5,
            "MIN": 0.001,
            "NAME": "edgeWidth",
            "TYPE": "float"
        },
        {
            "DEFAULT": 1.1,
            "MAX": 4,
            "MIN": 0,
            "NAME": "burn",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, inUV); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, inUV); }

const float TAU = 6.283185307179586;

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
float hash(vec2 cell) {
  return float_0_to_1_from_uint(uint_hash_2D_to_1D(floatBitsToUint(cell)));
}

// A unit vector pointing somewhere random, one per lattice corner.
vec2 gradient_at(vec2 cell) {
  float angle = hash(cell) * TAU;
  return vec2(cos(angle), sin(angle));
}

// Gradient noise, not value noise: interpolating *slopes* between the lattice
// corners instead of values is what keeps its contours off the grid. Value noise
// puts its isolines along the lattice, which shows up as blocky steps exactly
// where this shader is most visible - along the burning edge.
float gradient_noise(vec2 p) {
  vec2 cell = floor(p);
  vec2 f = p - cell;
  // Quintic rather than cubic, so the second derivative is continuous too and
  // no creases show through the threshold.
  vec2 w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  float corner00 = dot(gradient_at(cell), f);
  float corner10 = dot(gradient_at(cell + vec2(1.0, 0.0)), f - vec2(1.0, 0.0));
  float corner01 = dot(gradient_at(cell + vec2(0.0, 1.0)), f - vec2(0.0, 1.0));
  float corner11 = dot(gradient_at(cell + vec2(1.0, 1.0)), f - vec2(1.0, 1.0));
  return mix(mix(corner00, corner10, w.x), mix(corner01, corner11, w.x), w.y);
}

// Turning each octave as well as doubling it, so their lattices never line up
// and the sum keeps no preferred direction.
const mat2 OCTAVE_TURN = mat2(0.8, 0.6, -0.6, 0.8);

// Five octaves with halving amplitudes. Gradient noise spans about
// -0.7071..0.7071, so scaling by that and clamping is what guarantees the 0..1
// the remap below needs to hit both endpoints exactly.
float fractal_noise(vec2 p) {
  float sum = 0.0;
  float amplitude = 0.5;
  float total = 0.0;
  for (int octave = 0; octave < 5; octave++) {
    sum += gradient_noise(p) * amplitude;
    total += amplitude;
    p = OCTAVE_TURN * p * 2.0;
    amplitude *= 0.5;
  }
  return clamp(0.5 + 0.7071067811865476 * (sum / total), 0.0, 1.0);
}

// How far through the sweep this point is, in 0..1. A plain diagonal gradient
// gives the ink its direction of travel; mixing noise into it is what breaks the
// front into tendrils. Both sides are in 0..1, so the mix is too.
float ink_phase(vec2 uv) {
  float aspect = RENDERSIZE.x / RENDERSIZE.y;
  float gradient = (uv.x + uv.y) * 0.5;
  float noise = fractal_noise(uv * vec2(aspect, 1.0) * scale);
  return mix(gradient, noise, tendrils);
}

void main() {
  vec2 uv = isf_FragNormCoord.xy;

  // Remap progress so 0 and 1 are exact: at 0 no ink has spread, at 1 all of it
  // has, whatever the edge width.
  float shifted = progress * (1.0 + edgeWidth);
  // 1 = still showing `from`, 0 = fully soaked through to `to`.
  float mask = smoothstep(shifted - edgeWidth, shifted, ink_phase(uv));

  vec4 from_color = getFromColor(uv);
  vec4 to_color = getToColor(uv);
  vec3 color = mix(to_color.rgb, from_color.rgb, mask);

  // The burn: a warm band that peaks on the boundary and vanishes wherever the
  // mask has settled, so it costs nothing at either endpoint.
  float rim = 1.0 - abs(mask * 2.0 - 1.0);
  vec3 ember = vec3(1.0, 0.62, 0.26);
  color += rim * rim * burn * ember * (1.0 - color);

  gl_FragColor = vec4(color, mix(to_color.a, from_color.a, mask));
}
