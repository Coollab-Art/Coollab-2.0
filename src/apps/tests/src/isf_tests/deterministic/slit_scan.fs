/*{
  "ISFVSN": "2",
  "CATEGORIES": [
    "TEST-GLSL FX"
  ],
  "INPUTS": [
    {
      "NAME": "inputImage",
      "TYPE": "image"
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
  vec2 pixels = gl_FragCoord.xy;

  // if (FRAMEINDEX == 0) {
  //   if (pixels.y < 1) {
  //     gl_FragColor = IMG_NORM_PIXEL(inputImage, vec2(uv.x, 0.5));
  //   }
  // } else {
  //   gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x, pixels.y));
  //   if (pixels.y >= 48) {
  //     gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x, pixels.y - 48));
  //   }
  // }
  // return;

  // if (FRAMEINDEX == 0) {
  //   gl_FragColor = vec4(0.0);
  //   return;
  // }

  // Shift the buffer down by one row and write the input's center row at the top
  if (pixels.y < 2.0) {
    // Bottom row: sample the center row of the input image
    gl_FragColor = IMG_NORM_PIXEL(inputImage, vec2(uv.x, 0.5));
  } else {
    // All other rows: shift up by reading the row below from the previous frame
    gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x, pixels.y - 0.5));
  }
}
