/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ]
}*/

void main() { gl_FragColor = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord); }
