/*{
    "DESCRIPTION": "Reads its image at the level 2, which a host without mipmaps reads at its base level",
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
