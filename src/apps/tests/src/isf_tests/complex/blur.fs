/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ],
    "PASSES": [
        {
            "TARGET": "wipImage",
            "FLOAT": true
        },
        {
            "FLOAT": true
        }
    ]
}*/

void main() {
  vec2 uv = isf_FragNormCoord;
  vec3 sum = vec3(0);
  for (int i = -20; i <= 20; ++i) {
    float offset = float(i) / RENDERSIZE.y;
    if (PASSINDEX == 0) {
      sum += IMG_NORM_PIXEL(inputImage, uv + vec2(offset, 0)).rgb;
    } else {
      sum += IMG_NORM_PIXEL(wipImage, uv + vec2(0, offset)).rgb;
    }
  }
  gl_FragColor = vec4(sum / 41., 1.);
}
