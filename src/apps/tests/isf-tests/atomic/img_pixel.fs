/*{
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "TYPE": "image",
            "NAME": "inputImage"
        }
    ]
}*/

void main() { gl_FragColor = IMG_PIXEL(inputImage, gl_FragCoord.xy); }
