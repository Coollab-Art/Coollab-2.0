/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "Coollab (MIT)",
    "DESCRIPTION": "A wavefront crosses the frame, and near its crest both images are displaced along the sweep as if seen through a lens, with the three colour channels bent by slightly different amounts. The displacement is windowed so it swells in and back out, which is what leaves the two endpoints untouched.",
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
            "DEFAULT": 45,
            "MAX": 360,
            "MIN": 0,
            "NAME": "angle",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.18,
            "MAX": 0.6,
            "MIN": 0.02,
            "NAME": "waveWidth",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.06,
            "MAX": 0.4,
            "MIN": 0,
            "NAME": "amplitude",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.09,
            "MAX": 1,
            "MIN": 0,
            "NAME": "chromaticSpread",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, clamp(inUV, 0.0, 1.0)); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, clamp(inUV, 0.0, 1.0)); }

const float TAU = 6.283185307179586;

vec2 sweep_direction() {
  float radians = angle * TAU / 360.0;
  return vec2(cos(radians), sin(radians));
}

// How far through the sweep this point is, in 0..1, measured along the sweep
// direction. Dividing by the direction's reach is what keeps a diagonal sweep
// inside 0..1 for every corner, whatever the angle.
float sweep_phase(vec2 uv) {
  vec2 direction = sweep_direction();
  float reach = abs(direction.x) + abs(direction.y);
  return (dot(uv - 0.5, direction) + reach * 0.5) / reach;
}

void main() {
  vec2 uv = isf_FragNormCoord.xy;

  // Remap progress so 0 and 1 are exact: at 0 the front has not entered, at 1 it
  // has left, whatever the wave is doing in between.
  float shifted = progress * (1.0 + waveWidth);
  float edge = shifted - waveWidth;

  // Distance to the front, in wave widths. The bump is the lens: strongest right
  // at the crest, nothing a wave away from it.
  float toFront = (sweep_phase(uv) - shifted) / waveWidth;
  float bump = exp(-toFront * toFront);

  // Windowed so the lens grows in and back out across the transition. Without
  // this the front would already be bending the image at progress 0, where it
  // sits on the very edge of the frame.
  float window = sin(TAU * 0.5 * progress);
  vec2 push = sweep_direction() * bump * window * amplitude;

  // Each channel reads the boundary through its own displacement, which is what
  // fringes the crest red-to-blue.
  vec2 uvR = uv + push * (1.0 - chromaticSpread);
  vec2 uvG = uv + push;
  vec2 uvB = uv + push * (1.0 + chromaticSpread);

  // 1 = still showing `from`, 0 = fully swept to `to`, per channel.
  vec3 mask = vec3(smoothstep(edge, shifted, sweep_phase(uvR)),
                   smoothstep(edge, shifted, sweep_phase(uvG)),
                   smoothstep(edge, shifted, sweep_phase(uvB)));

  vec3 from_color =
      vec3(getFromColor(uvR).r, getFromColor(uvG).g, getFromColor(uvB).b);
  vec3 to_color =
      vec3(getToColor(uvR).r, getToColor(uvG).g, getToColor(uvB).b);

  gl_FragColor = vec4(mix(to_color, from_color, mask),
                      mix(getToColor(uv).a, getFromColor(uv).a, mask.g));
}
