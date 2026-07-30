/*{
    "DESCRIPTION": "A named TARGET buffer with a fixed size (10x15) renders at that size; the output pass then samples it, so the exported image is at the requested resolution. Two passes on purpose: giving the LAST pass a TARGET is degenerate and the reference implementations disagree about it (desktop VVISF renders into the output buffer with a 10x15 viewport, i.e. a corner; the JS port stretches the buffer to the whole canvas). WIDTH/HEIGHT on a pass without a TARGET are ignored, matching both.",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ],
    "PASSES": [
        {
            "TARGET": "small",
            "WIDTH": "10",
            "HEIGHT": "15"
        },
        {}
    ]
}*/

void main() {
  if (PASSINDEX == 0) {
    gl_FragColor = IMG_PIXEL(inputImage, gl_FragCoord.xy);
  } else {
    gl_FragColor = IMG_NORM_PIXEL(small, isf_FragNormCoord);
  }
}
