/*{
    "DESCRIPTION": "A named TARGET buffer with a fixed size (15x10) renders at that size; the output pass then samples it, so the exported image is at the requested resolution. Two passes on purpose - see fixed_render_size_pixel.fs for why the single-named-pass form is degenerate.",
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
            "WIDTH": "15",
            "HEIGHT": "10"
        },
        {}
    ]
}*/

void main() {
  if (PASSINDEX == 0) {
    gl_FragColor = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
  } else {
    gl_FragColor = IMG_NORM_PIXEL(small, isf_FragNormCoord);
  }
}
