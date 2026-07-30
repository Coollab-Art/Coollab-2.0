/*{
    "CATEGORIES": [
        "Dissolve"
    ],
    "CREDIT": "Automatically converted from https://www.github.com/gl-transitions/gl-transitions/tree/master/FilmBurn.glsl",
    "DESCRIPTION": "Defines a custom texture() function that caused problems with our handling of builtin texture() functions",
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
            "DEFAULT": 2.31,
            "MAX": 10,
            "MIN": 0,
            "NAME": "Seed",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, inUV); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, inUV); }

// author: Anastasia Dunbar
// license: MIT
float sigmoid(float x, float a) {
  float b = pow(x * 2., a) / 2.;
  if (x > .5) {
    b = 1. - pow(2. - (x * 2.), a) / 2.;
  }
  return b;
}
// --- DETERMINISTIC HASH FUNCTIONS ---
uint uint_hash_1D_to_1D(uint seed) {
    seed += (seed << 10u); seed ^= (seed >> 6u);
    seed += (seed << 3u);  seed ^= (seed >> 11u);
    seed += (seed << 15u); return seed;
}
uint uint_hash_2D_to_1D(uvec2 seed) {
    return uint_hash_1D_to_1D(seed.x ^ uint_hash_1D_to_1D(seed.y));
}
uint uint_hash_3D_to_1D(uvec3 seed) {
    return uint_hash_1D_to_1D(seed.x ^ uint_hash_2D_to_1D(seed.yz));
}
float float_0_to_1_from_uint(uint x) {
    const float UINT_MAX_AS_FLOAT = 4294967295.;
    return float(x) / UINT_MAX_AS_FLOAT;
}
// ------------------------------------

// Replaced original fract(sin(...)) noise with deterministic bitwise hashing for cross-GPU consistency.
float rand(float co) { 
    return float_0_to_1_from_uint(uint_hash_2D_to_1D(uvec2(uint(co), floatBitsToUint(Seed)))); 
}
float rand(vec2 co) {
  uvec2 u = uvec2(floatBitsToUint(co.x), floatBitsToUint(co.y));
  return float_0_to_1_from_uint(uint_hash_2D_to_1D(u));
}
float apow(float a, float b) { return pow(abs(a), b) * sign(b); }
vec3 pow3(vec3 a, vec3 b) {
  return vec3(apow(a.r, b.r), apow(a.g, b.g), apow(a.b, b.b));
}
float smooth_mix(float a, float b, float c) {
  return mix(a, b, sigmoid(c, 2.));
}
float random(vec2 co, float shft) {
  uvec2 c = uvec2(ivec2(co + 10.0));
  uint s0 = uint(floor(shft));
  uint s1 = s0 + 1u;
  uint seed_uint = floatBitsToUint(Seed);
  float h0 = float_0_to_1_from_uint(uint_hash_3D_to_1D(uvec3(c, s0 ^ seed_uint)));
  float h1 = float_0_to_1_from_uint(uint_hash_3D_to_1D(uvec3(c, s1 ^ seed_uint)));
  return smooth_mix(h0, h1, fract(shft));
}
float smooth_random(vec2 co, float shft) {
  return smooth_mix(
      smooth_mix(random(floor(co), shft),
                 random(floor(co + vec2(1., 0.)), shft), fract(co.x)),
      smooth_mix(random(floor(co + vec2(0., 1.)), shft),
                 random(floor(co + vec2(1., 1.)), shft), fract(co.x)),
      fract(co.y));
}
vec4 texture(vec2 p) {
  return mix(getFromColor(p), getToColor(p), sigmoid(progress, 10.));
}
#define pi 3.14159265358979323
#define clamps(x) clamp(x, 0., 1.)

vec4 transition(vec2 p) {
  vec3 f = vec3(0.);
  for (float i = 0.; i < 13.; i++) {
    f += sin(((p.x * rand(i) * 6.) + (progress * 8.)) + rand(i + 1.43)) *
         sin(((p.y * rand(i + 4.4) * 6.) + (progress * 6.)) + rand(i + 2.4));
    f += 1. -
         clamps(length(p - vec2(smooth_random(vec2(progress * 1.3), i + 1.),
                                smooth_random(vec2(progress * .5), i + 6.25))) *
                mix(20., 70., rand(i)));
  }
  f += 4.;
  f /= 11.;
  f = pow3(f * vec3(1., 0.7, 0.6), vec3(1., 2. - sin(progress * pi), 1.3));
  f *= sin(progress * pi);

  p -= .5;
  p *=
      1. + (smooth_random(vec2(progress * 5.), 6.3) * sin(progress * pi) * .05);
  p += .5;

  vec4 blurred_image = vec4(0.);
  float bluramount = sin(progress * pi) * .03;
#define repeats 50.
  for (float i = 0.; i < repeats; i++) {
    vec2 q = vec2(cos(degrees((i / repeats) * 360.)),
                  sin(degrees((i / repeats) * 360.))) *
             (rand(vec2(i, p.x + p.y)) + bluramount);
    vec2 uv2 = p + (q * bluramount);
    blurred_image += texture(uv2);
  }
  blurred_image /= repeats;

  return blurred_image + vec4(f, 0.);
}

void main() { gl_FragColor = transition(isf_FragNormCoord.xy); }