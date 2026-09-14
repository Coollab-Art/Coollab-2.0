/*{
    "ISFVSN": "2.0",
    "IMPORTED": {
        "importedImage": {
            "PATH": "sampling_coordinates.png"
        }
    },
    "INPUTS": [
        {
            "NAME": "x_position",
            "TYPE": "float"
        }
    ]
}*/

void main() { 
    vec2 pixels = gl_FragCoord.xy;
    vec2 uv = isf_FragNormCoord;
    gl_FragColor = IMG_NORM_PIXEL(importedImage, vec2(x_position, 0.5)); 
}
