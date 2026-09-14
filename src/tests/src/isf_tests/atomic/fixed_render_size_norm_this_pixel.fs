/*{
    "DESCRIPTION": "A named TARGET buffer with a fixed size (10x15) renders at that size; the output pass then samples it, so the exported image is at the requested resolution. Two passes on purpose - see fixed_render_size_pixel.fs for why the single-named-pass form is degenerate.",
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
    gl_FragColor = IMG_NORM_THIS_PIXEL(inputImage);
  } else {
    gl_FragColor = IMG_NORM_PIXEL(small, isf_FragNormCoord);
  }
}
