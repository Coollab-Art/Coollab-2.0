/*{
    "DESCRIPTION": "Shows its image as it receives it",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    gl_FragColor = IMG_THIS_NORM_PIXEL(inputImage);
}
