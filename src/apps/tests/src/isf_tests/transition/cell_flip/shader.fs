/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "Coollab (MIT)",
    "DESCRIPTION": "The frame is diced into cells that turn over one at a time, each shrinking and tilting away as the old image leaves it and the new one rises back up. A per-cell delay staggers them, so the sweep reads as a shuffle rather than a wipe.",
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
            "DEFAULT": 7,
            "MAX": 40,
            "MIN": 1,
            "NAME": "cellCount",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.6,
            "MAX": 1,
            "MIN": 0,
            "NAME": "stagger",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.3,
            "MAX": 1,
            "MIN": 0.01,
            "NAME": "flipWindow",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.35,
            "MAX": 2,
            "MIN": 0,
            "NAME": "tilt",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, clamp(inUV, 0.0, 1.0)); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, clamp(inUV, 0.0, 1.0)); }

float hash(vec2 cell) {
  return fract(sin(dot(cell, vec2(127.1, 311.7))) * 43758.5453123);
}

// Turn `uv` about `pivot` by `radians`, correcting for the frame's aspect so a
// cell rotates squarely instead of shearing.
vec2 rotate_about(vec2 uv, vec2 pivot, float radians) {
  float aspect = RENDERSIZE.x / RENDERSIZE.y;
  vec2 offset = (uv - pivot) * vec2(aspect, 1.0);
  float c = cos(radians);
  float s = sin(radians);
  vec2 turned = vec2(offset.x * c - offset.y * s, offset.x * s + offset.y * c);
  return pivot + turned / vec2(aspect, 1.0);
}

// A cell leaves at `scale` 1 and shrinks as it goes; the incoming one does the
// reverse. Both are the identity at their own end of the flip, which is what
// keeps the two endpoints pixel-exact.
vec2 scale_about(vec2 uv, vec2 pivot, float scale) {
  return pivot + (uv - pivot) * scale;
}

void main() {
  vec2 uv = isf_FragNormCoord.xy;

  vec2 grid = uv * cellCount;
  vec2 cell = floor(grid);
  vec2 center = (cell + 0.5) / cellCount;

  // How far through the sweep this cell is, in 0..1: a diagonal gradient for
  // direction, blended with a per-cell hash so neighbours do not land together.
  // Both sides are in 0..1, so the blend is too.
  float gradient = (center.x + center.y) * 0.5;
  float phase = mix(gradient, hash(cell), stagger);

  // Remap progress so 0 and 1 are exact: at 0 no cell has begun to turn, at 1
  // every one has finished, whatever the flip window.
  float shifted = progress * (1.0 + flipWindow);
  // 1 = this cell still shows `from`, 0 = it has finished turning to `to`.
  float mask = smoothstep(shifted - flipWindow, shifted, phase);

  // Each side is sampled through its own turn, so it arrives upright and full
  // size exactly when it takes over.
  vec2 leavingUV =
      rotate_about(scale_about(uv, center, 2.0 - mask), center, (1.0 - mask) * tilt);
  vec2 arrivingUV =
      rotate_about(scale_about(uv, center, 1.0 + mask), center, -mask * tilt);

  vec4 from_color = getFromColor(leavingUV);
  vec4 to_color = getToColor(arrivingUV);

  gl_FragColor = vec4(mix(to_color.rgb, from_color.rgb, mask),
                      mix(to_color.a, from_color.a, mask));
}
