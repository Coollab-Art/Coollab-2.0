/*{
    "DESCRIPTION": "Sampling currently seems broken in coollab - this test should render like this : https://editor.isf.video/shaders/6a58b341a7c27b001a6adcfa",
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

  if (pixels.y < 20.0) {
    gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); // bottom row = red
  } else if (pixels.y < 40.0) {
    gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); // row 1 = green
  } else if (pixels.y < 60.0) {
    gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); // row 2 = blue
  } else {
    if (uv.x < 0.25) {
      gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0);
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(1.5, pixels.y));
    } else if (uv.x < 0.5) {
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(1.5, pixels.y));
    } else if (uv.x < 0.75) {
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(2.5, pixels.y));
    } else {
      gl_FragColor = IMG_PIXEL(slitBuffer, vec2(0.7, pixels.y));
    }
  }
}
