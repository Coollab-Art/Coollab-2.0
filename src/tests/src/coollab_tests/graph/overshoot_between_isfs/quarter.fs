/*{
    "DESCRIPTION": "A quarter of its image's colour",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    gl_FragColor = vec4(IMG_THIS_NORM_PIXEL(inputImage).rgb / 4.0, 1.0);
}
