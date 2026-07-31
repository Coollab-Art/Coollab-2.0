/*{
    "CREDIT": "by VIDVOX",
    "ISFVSN": "2",
    "CATEGORIES": [
        "Stylize"
    ],
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

#if __VERSION__ <= 120
varying vec2 left_coord;
varying vec2 right_coord;
#else
in vec2 left_coord;
in vec2 right_coord;
#endif

vec4 get_pixel(vec2 coord) {
  vec2 snapped = (floor(coord * RENDERSIZE) + 0.5) / RENDERSIZE;
  return IMG_NORM_PIXEL(inputImage, snapped);
}

void main() {

  vec4 colorL = get_pixel(left_coord);
  vec4 colorR = get_pixel(right_coord);

  gl_FragColor = vec4(abs(colorL.rgb - colorR.rgb), 1.);
}