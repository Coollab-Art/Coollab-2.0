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

  if (FRAMEINDEX == 0) {
    // Frame 0: write known colors at specific rows
    if (pixels.y < 1.0) {
      gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); // bottom row = red
    } else if (pixels.y < 2.0) {
      gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); // row 1 = green
    } else if (pixels.y < 3.0) {
      gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); // row 2 = blue
    } else {
      gl_FragColor = vec4(0.5, 0.5, 0.5, 1.0); // everything else = gray
    }
  } else {
    // Frame 1: test reading from slitBuffer with different offsets
    // Divide the image into horizontal bands to test different offsets
    if (uv.x < 0.25) {
      // Left quarter: read with offset 0 (should read same row = what was written)
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x * 4.0, pixels.y));
    } else if (uv.x < 0.5) {
      // Second quarter: read with offset -0.5 (the old code's offset)
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x * 4.0 - RENDERSIZE.x, pixels.y - 0.5));
    } else if (uv.x < 0.75) {
      // Third quarter: read with offset -1.0 (my proposed fix)
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(pixels.x * 4.0 - RENDERSIZE.x * 2.0, pixels.y - 1.0));
    } else {
      // Right quarter: show the raw pixels.y value for reference
      float normalized_y = pixels.y / RENDERSIZE.y;
      gl_FragColor = vec4(normalized_y, normalized_y, normalized_y, 1.0);
    }
  }
}
