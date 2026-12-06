/*{
    "DESCRIPTION": "Tints its image orange, reading it through a raw texture2D",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    vec4 image = texture2D(inputImage, isf_FragNormCoord);
    gl_FragColor = vec4(image.rgb * vec3(1.0, 0.6, 0.2), image.a);
}
