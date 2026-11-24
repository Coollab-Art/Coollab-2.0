/*{
    "DESCRIPTION": "A 5x5 box blur of its image",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    vec2 texel = 1.0 / RENDERSIZE;
    vec4 sum = vec4(0.0);
    for (int x = -2; x <= 2; x++) {
        for (int y = -2; y <= 2; y++) {
            vec2 coord = isf_FragNormCoord + vec2(float(x), float(y)) * texel;
            sum += IMG_NORM_PIXEL(inputImage, coord);
        }
    }
    gl_FragColor = sum / 25.0;
}
