/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "Coollab (MIT)",
    "DESCRIPTION": "The wipe boundary is a metaball field, so the new image arrives as rounded blobs that swell out of seed points and fuse into each other, and the moving boundary carries a glowing rim.",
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
            "DEFAULT": 0.22,
            "MAX": 0.6,
            "MIN": 0.05,
            "NAME": "blobSize",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.12,
            "MAX": 0.5,
            "MIN": 0.001,
            "NAME": "edgeWidth",
            "TYPE": "float"
        },
        {
            "DEFAULT": 0.6,
            "MAX": 3,
            "MIN": 0,
            "NAME": "edgeGlow",
            "TYPE": "float"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, inUV); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, inUV); }

// Where the blobs swell from. Scattered rather than on a grid so the fusing
// reads as organic instead of as a pattern.
const int BLOB_COUNT = 6;
vec2 blob_center(int i) {
  if (i == 0) return vec2(0.25, 0.30);
  if (i == 1) return vec2(0.72, 0.22);
  if (i == 2) return vec2(0.50, 0.56);
  if (i == 3) return vec2(0.18, 0.78);
  if (i == 4) return vec2(0.85, 0.66);
  return vec2(0.57, 0.90);
}

// How far through the sweep this point is, in 0..1: 0 at the heart of a blob, 1
// out where none of them reach. Summing the bumps before squashing the total
// into 0..1 is what makes two blobs merge into one rounded shape rather than
// crossing with a seam - the metaball trick.
float blob_phase(vec2 uv) {
  float aspect = RENDERSIZE.x / RENDERSIZE.y;
  float total = 0.0;
  for (int i = 0; i < BLOB_COUNT; i++) {
    vec2 offset = (uv - blob_center(i)) * vec2(aspect, 1.0);
    total += exp(-dot(offset, offset) / (blobSize * blobSize));
  }
  // Subtracting from 1 rather than exp(-total): a blob's own bump is exactly 1 at
  // its centre, so the total there always reaches 1 and the phase always reaches
  // 0 - which is what makes the blobs start growing the instant progress leaves
  // 0. exp(-total) instead bottoms out around 0.3, so nothing appeared until
  // progress was past a quarter. Still bounded to 0..1, so the endpoints stay
  // exact.
  return clamp(1.0 - total, 0.0, 1.0);
}

void main() {
  vec2 uv = isf_FragNormCoord.xy;

  // Remap progress so 0 and 1 are exact: at 0 nothing has swelled, at 1
  // everything has, whatever the edge width.
  float shifted = progress * (1.0 + edgeWidth);
  // 1 = still showing `from`, 0 = fully taken over by `to`.
  float mask = smoothstep(shifted - edgeWidth, shifted, blob_phase(uv));

  vec4 from_color = getFromColor(uv);
  vec4 to_color = getToColor(uv);
  vec3 color = mix(to_color.rgb, from_color.rgb, mask);

  // A band that peaks where the boundary is and vanishes wherever the mask has
  // settled, so it costs nothing at either endpoint.
  float rim = 1.0 - abs(mask * 2.0 - 1.0);
  color += rim * rim * edgeGlow * (1.0 - color);

  gl_FragColor = vec4(color, mix(to_color.a, from_color.a, mask));
}
