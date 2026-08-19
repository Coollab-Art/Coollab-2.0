/*{
    "DESCRIPTION": "Pixel-precise IMG_PIXEL reads of a persistent buffer. Three colored bands at the bottom; the rest samples fixed columns of the previous frame AT ITS OWN ROW, a self-referential fixed point that must stay transparent forever from a cold start. CAREFUL: editor.isf.video renders this wrongly (full vertical bands): its regex-based macro expansion truncates IMG_PIXEL(img, vec2(a, b)) at the inner comma into the broadcast vec2(a), sampling a fixed pixel. Hoist the coord into a variable to compare against the editor.",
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
