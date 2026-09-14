/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "float",
            "NAME": "render_size",
            "LABEL": "Render Size",
            "MIN": 0,
            "MAX": 1000,
            "DEFAULT": 2
        }
    ],
    "IMPORTED": {
        "importedImage": {
            "PATH": "../isf_test_image.png"
        }
    },
    "PASSES": [
        {
            "TARGET": "sized",
            "WIDTH": "$render_size",
            "HEIGHT": "$render_size*2"
        },
        {}
    ]
}*/

void main() {
  if (PASSINDEX == 0) {
    gl_FragColor = IMG_NORM_PIXEL(importedImage, isf_FragNormCoord);
  } else {
    gl_FragColor = IMG_NORM_PIXEL(sized, isf_FragNormCoord);
  }
}
