/*{
    "DESCRIPTION": "The vertex shader is allowed to read and write the positions of the vertices set by isf_vertShaderInit(). cf `Vertex Shader Support.md`",
    "CREDIT": "VIDVOX",
    "INPUTS": [
        {
            "NAME": "inputImage",
            "TYPE": "image"
        },
        {
            "DEFAULT": [10, 90],
            "MIN": [0, 0],
            "MAX": [1000, 1000],
            "LABEL": "Top Left",
            "NAME": "topleft",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [15, 5],
            "MIN": [0, 0],
            "MAX": [1000, 1000],
            "LABEL": "Bottom Left",
            "NAME": "bottomleft",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [126, 94],
            "MIN": [0, 0],
            "MAX": [1000, 1000],
            "LABEL": "Top Right",
            "NAME": "topright",
            "TYPE": "point2D"
        },
        {
            "DEFAULT": [100, 7],
            "MIN": [0, 0],
            "MAX": [1000, 1000],
            "LABEL": "Bottom Right",
            "NAME": "bottomright",
            "TYPE": "point2D"
        }
    ],
    "ISFVSN": "2"
}*/

void main() {
  vec4 test = IMG_THIS_PIXEL(inputImage);
  gl_FragColor = test;
}
