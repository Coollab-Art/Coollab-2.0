/*{
    "DESCRIPTION": "Stretches the greys between 0.50 and 0.52 of its image to black to white",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    float grey = IMG_THIS_NORM_PIXEL(inputImage).r;
    gl_FragColor = vec4(vec3((grey - 0.50) / 0.02), 1.0);
}
