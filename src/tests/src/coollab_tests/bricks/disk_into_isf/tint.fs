/*{
    "DESCRIPTION": "Tints its image orange",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    vec4 image = IMG_THIS_NORM_PIXEL(inputImage);
    gl_FragColor = vec4(image.rgb * vec3(1.0, 0.6, 0.2), image.a);
}
