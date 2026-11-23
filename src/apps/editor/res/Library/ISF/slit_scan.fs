/*{
    "ISFVSN": "2",
    "CATEGORIES": [
        "TEST-GLSL FX"
    ],
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "NAME": "speed",
            "TYPE": "float",
            "MIN": 1,
            "MAX": 100
        }
    ],
    "PASSES": [
        {
            "TARGET": "slitBuffer",
            "PERSISTENT": true
        }
    ]
}*/

void main() {
  vec2 uv = isf_FragNormCoord;

  // Shift the buffer down by one row and write the input's center row at the
  // top
  float row_height = 1.0 / RENDERSIZE.y * speed;
  if (uv.y > 1.0 - row_height) {
    // Top row: sample the center row of the input image
    gl_FragColor = IMG_NORM_PIXEL(inputImage, vec2(uv.x, 0.5));
  } else {
    // All other rows: shift down by reading the row above from the previous
    // frame
    gl_FragColor = IMG_NORM_PIXEL(slitBuffer, vec2(uv.x, uv.y + row_height));
  }
}
