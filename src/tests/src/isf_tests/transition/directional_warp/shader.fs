/*{
    "CATEGORIES": [
        "Transition"
    ],
    "CREDIT": "pschroen (MIT). Converted from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/directionalwarp.glsl",
    "DESCRIPTION": "A soft diagonal wipe that scales each image toward the wipe line as it passes. The plain counterpart to inverted_page_curl: same convention, four lines of math, so a failure here is a failure of the convention rather than of the shader.",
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
            "DEFAULT": 0.1,
            "MAX": 1,
            "MIN": 0,
            "NAME": "smoothness",
            "TYPE": "float"
        },
        {
            "DEFAULT": [
                -1,
                1
            ],
            "MAX": [
                1,
                1
            ],
            "MIN": [
                -1,
                -1
            ],
            "NAME": "direction",
            "TYPE": "point2D"
        }
    ],
    "ISFVSN": "2"
}*/

vec4 getFromColor(vec2 inUV) { return IMG_NORM_PIXEL(startImage, inUV); }
vec4 getToColor(vec2 inUV) { return IMG_NORM_PIXEL(endImage, inUV); }

const vec2 center = vec2(0.5, 0.5);

vec4 transition(vec2 uv) {
  vec2 v = normalize(direction);
  v /= abs(v.x) + abs(v.y);
  float d = v.x * center.x + v.y * center.y;
  float m = 1.0 - smoothstep(-smoothness, 0.0, v.x * uv.x + v.y * uv.y - (d - 0.5 + progress * (1.0 + smoothness)));
  return mix(getFromColor((uv - 0.5) * (1.0 - m) + 0.5), getToColor((uv - 0.5) * m + 0.5), m);
}

void main() { gl_FragColor = transition(isf_FragNormCoord.xy); }
