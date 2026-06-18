/*{
    "DESCRIPTION": "Must export an image at the requested resolution, not the fixed size set in PASSES (15x10)",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ],
    "PASSES": [
        {
            "WIDTH": "15",
            "HEIGHT": "10"
        }
    ]
}*/

void main() { gl_FragColor = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord); }
