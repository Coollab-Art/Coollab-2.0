/*{
    "DESCRIPTION": "Shows its image over red",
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
    gl_FragColor = vec4(mix(vec3(1.0, 0.0, 0.0), image.rgb, image.a), 1.0);
}
