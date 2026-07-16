/*{
  "ISFVSN": "2",
  "CATEGORIES": [
    "TEST-GLSL FX"
  ],
  "INPUTS": [],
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

  if(pixels.y < 3.0) {
    if (pixels.y < 1.0) {
      gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); // bottom row = red
    } else if (pixels.y < 2.0) {
      gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); // row 1 = green
    } else if (pixels.y < 3.0) {
      gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); // row 2 = blue
    }
  } else {
    if (uv.x < 0.25) {
        gl_FragColor = IMG_PIXEL(slitBuffer, vec2(0.5, pixels.y));
    } else if (uv.x < 0.5) {
        gl_FragColor = IMG_PIXEL(slitBuffer, vec2(1.5, pixels.y));
    } else if (uv.x < 0.75) {
        gl_FragColor = IMG_PIXEL(slitBuffer, vec2(2.5, pixels.y));
    } else {
        gl_FragColor = IMG_PIXEL(slitBuffer, vec2(0.7, pixels.y));
    }
  }
}
