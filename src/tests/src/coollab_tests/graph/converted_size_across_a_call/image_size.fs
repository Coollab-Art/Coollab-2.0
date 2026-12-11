/*{
    "DESCRIPTION": "Shows the size of its image, in thousands of pixels, as red and green",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    gl_FragColor = vec4(IMG_SIZE(inputImage) / 2048.0, 0.0, 1.0);
}
