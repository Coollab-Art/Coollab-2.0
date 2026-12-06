/*{
    "DESCRIPTION": "Blurs its image by reading it at the level 2, 4 texels across",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    gl_FragColor = textureLod(inputImage, isf_FragNormCoord, 2.0);
}
