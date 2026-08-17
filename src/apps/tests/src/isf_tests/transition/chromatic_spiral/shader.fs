/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "Coollab (MIT)",
    "DESCRIPTION": "Ours: the wipe boundary is an Archimedean spiral unwinding from the center, and the three colour channels cross it at slightly different moments, so the moving edge fringes red-to-blue. Written to be short enough to read as example code - a Coollab transition is a mask plus a mix.",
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
            "DEFAULT": 1.5,
            "MAX": 6,
            "MIN": 0,
            "NAME": "turns",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.08,
            "MAX": 0.5,
            "MIN": 0.001,
            "NAME": "edgeWidth",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.06,
            "MAX": 0.5,
            "MIN": 0,
            "NAME": "chromaticSpread",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, inUV); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, inUV); }

const float TAU = 6.283185307179586;

// How far through the sweep this point is, in 0..1. Sweeping the threshold from
// 0 to 1 rotates a radar-like arm once around; offsetting the angle by the
// radius is what bends that arm into a spiral, and `turns` says how tightly.
float spiral_phase(vec2 uv) {
  vec2 centered = uv - 0.5;
  float radius = length(centered) / 0.7071067811865476; // 0..1, corner is 1
  float angle = (atan(centered.y, centered.x) + TAU * 0.5) / TAU; // 0..1
  return fract(angle + radius * turns);
}

// The mask for one channel. `offset` shifts the channel's boundary in time,
// which is what fringes the moving edge.
float sweep(vec2 uv, float offset) {
  // Remap progress so that 0 and 1 are exact: at 0 nothing has swept, at 1
  // everything has, whatever the edge width and the channel offset.
  float shifted = progress * (1.0 + edgeWidth + chromaticSpread) - offset * chromaticSpread;
  return smoothstep(shifted - edgeWidth, shifted, spiral_phase(uv));
}

void main() {
  vec2 uv = isf_FragNormCoord.xy;
  vec4 from_color = getFromColor(uv);
  vec4 to_color = getToColor(uv);

  // 1 = still showing `from`, 0 = fully swept to `to`, per channel.
  vec3 mask = vec3(sweep(uv, 0.0), sweep(uv, 0.5), sweep(uv, 1.0));

  gl_FragColor = vec4(mix(to_color.rgb, from_color.rgb, mask), mix(to_color.a, from_color.a, mask.g));
}
