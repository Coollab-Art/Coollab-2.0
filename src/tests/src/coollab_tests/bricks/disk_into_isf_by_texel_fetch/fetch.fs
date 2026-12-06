/*{
    "DESCRIPTION": "Pixelates its image: each 8x8 block of pixels shows the texel at its corner, read by texelFetch",
    "ISFVSN": "2.0",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

void main() {
    vec2 texel_per_pixel = vec2(textureSize(inputImage, 0)) / RENDERSIZE;
    ivec2 block = ivec2(floor(gl_FragCoord.xy / 8.0) * 8.0 * texel_per_pixel);
    gl_FragColor = texelFetch(inputImage, block, 0);
}
