/*{
    "ISFVSN": "2",
    "INPUTS": [
        {
            "NAME": "audioVolume",
            "LABEL": "Audio",
            "TYPE": "audio",
            "MAX": 1
        }
    ]
}*/

void main() {
  vec2 uv = isf_FragNormCoord;
  uv = uv * 2. - 1.;
  uv.x *= RENDERSIZE.x / RENDERSIZE.y;
  gl_FragColor =
      vec4(vec3(1. - step(IMG_PIXEL(audioVolume, vec2(0)).r, length(uv))), 1.);
}