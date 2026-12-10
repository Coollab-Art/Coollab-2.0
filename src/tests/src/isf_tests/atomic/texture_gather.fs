/*{
    "DESCRIPTION": "textureGather checked against texelFetch: each pixel gathers the 2x2 texels of the cell it falls in, from its red then its green channel, by GL's order (counter-clockwise from the upper left: (i0, j1), (i1, j1), (i1, j0), (i0, j0), j up), and compares them with the four texels fetched. Where all agree it shows the cell's lower-left texel, where one does not magenta. The uv sits on the corner the four texels share, which no rounding moves off the cell.",
    "ISFVSN": "2",
    "CATEGORIES": [
        "TEST-GLSL FX"
    ],
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        }
    ]
}*/

bool same(vec4 gathered, vec4 expected) {
  return all(lessThan(abs(gathered - expected), vec4(0.002)));
}

void main() {
  vec2 size = IMG_SIZE(inputImage);
  vec2 cell = floor(isf_FragNormCoord * (size - 1.0));
  vec2 uv = (cell + 1.0) / size;
  ivec2 lower_left = ivec2(cell);
  vec4 i0j0 = texelFetch(inputImage, lower_left, 0);
  vec4 i1j0 = texelFetch(inputImage, lower_left + ivec2(1, 0), 0);
  vec4 i0j1 = texelFetch(inputImage, lower_left + ivec2(0, 1), 0);
  vec4 i1j1 = texelFetch(inputImage, lower_left + ivec2(1, 1), 0);
  bool red = same(textureGather(inputImage, uv), vec4(i0j1.r, i1j1.r, i1j0.r, i0j0.r));
  bool green = same(textureGather(inputImage, uv, 1), vec4(i0j1.g, i1j1.g, i1j0.g, i0j0.g));
  gl_FragColor = red && green ? vec4(i0j0.rgb, 1.0) : vec4(1.0, 0.0, 1.0, 1.0);
}
