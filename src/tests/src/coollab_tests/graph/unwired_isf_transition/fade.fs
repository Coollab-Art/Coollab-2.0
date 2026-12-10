/*{
    "DESCRIPTION": "Fades from one image to the other",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "startImage",
            "TYPE": "image"
        },
        {
            "NAME": "endImage",
            "TYPE": "image"
        },
        {
            "NAME": "progress",
            "TYPE": "float",
            "DEFAULT": 0.5
        }
    ]
}*/

void main() {
    vec4 start = IMG_THIS_NORM_PIXEL(startImage);
    vec4 end = IMG_THIS_NORM_PIXEL(endImage);
    gl_FragColor = mix(start, end, progress);
}
